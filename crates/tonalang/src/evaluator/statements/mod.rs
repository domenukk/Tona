//! Statement evaluation, module/import resolution, and user-defined synth/preset dispatch.

use super::{
    DIRECTIVE_VALUE_OFF, DIRECTIVE_VALUE_ON, Declaration, EVENT_AUTOMATE, Environment, Evaluator,
    Expression, HashMap, KW_ACTIVE, KW_ARRANGE, KW_AUTOMIX, KW_BPM, KW_CUE, KW_FOCUS, KW_GROOVE,
    KW_KIT, KW_LOOP, KW_MASTERING, KW_METER, KW_PLAY, KW_ROOT, KW_SCALE, KW_SECTION,
    KW_SOLO_SECTION, KW_SWING, PresetBody, RuntimeValue, ScheduledEvent, Statement, String,
    ToString, Vec, format, kits, midi_to_note_name,
};
use crate::{
    evaluator::events_scheduling::{
        AutomationCurve as SchedulerAutomationCurve, schedule_automation,
    },
    types::constants::CURVE_STEP,
};

pub mod macros;
pub mod preset_overrides;

/// Beat tolerance for identifying section assignments placed at the song start (`beat 0.0`).
const SONG_START_BEAT_EPSILON: f64 = 1.0e-6;
/// Fallback 4/4 beats per bar when scanning `song` positions prior to directive evaluation.
const DEFAULT_BEATS_PER_BAR: f64 = 4.0;
/// Scheduled automation parameter name field key.
const PARAM_PARAMETER_KEY: &str = "parameter";
/// Scheduled automation end beat field key.
const PARAM_END_BEAT: &str = "end_beat";

/// Which `#section` (if any) plays at `beat 0.0` of the arrangement.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum OpeningSongSection {
    /// No `song { }` block exists; sections play sequentially from `beat 0.0`.
    #[default]
    Sequential,
    /// A `song { }` block exists, and no unmuted `#section` row plays at `beat 0.0`.
    NoneAtStart,
    /// A `song { }` block begins with unmuted `#section` at `beat 0.0`.
    Section(String),
}

impl Evaluator {
    /// Pre-scans `stmts` for an authoritative `song { }` block to identify the opening section.
    #[must_use]
    pub(crate) fn scan_opening_song_section(
        stmts: &[Statement],
        beats_per_bar: f64,
    ) -> OpeningSongSection {
        let bpb = if beats_per_bar > 0.0 {
            beats_per_bar
        } else {
            DEFAULT_BEATS_PER_BAR
        };
        let mut saw_song = false;
        for stmt in stmts {
            let Statement::Song(song) = stmt else {
                continue;
            };
            saw_song = true;
            for row in &song.rows {
                let crate::ast::SongRow::Section(sec) = row else {
                    continue;
                };
                let start_beat = sec.pos.as_ref().map_or(0.0, |p| p.to_beats(bpb));
                let is_muted = sec
                    .props
                    .iter()
                    .any(|p| matches!(p.prop, crate::ast::SongClipProp::Mute));
                if !is_muted && start_beat.abs() <= SONG_START_BEAT_EPSILON {
                    let clean = sec
                        .section_name
                        .trim_start_matches(['#', ':'])
                        .to_ascii_lowercase();
                    return OpeningSongSection::Section(clean);
                }
                return OpeningSongSection::NoneAtStart;
            }
        }
        if saw_song {
            OpeningSongSection::NoneAtStart
        } else {
            OpeningSongSection::Sequential
        }
    }

    /// Whether the current `#section` position plays at `beat 0.0` of the arrangement.
    #[must_use]
    fn is_at_opening_song_beat(&self) -> bool {
        if self.current_section_duration.is_none() {
            return true;
        }
        match &self.opening_song_section {
            OpeningSongSection::Sequential => {
                self.current_loop_offset.abs() <= SONG_START_BEAT_EPSILON
            }
            OpeningSongSection::NoneAtStart => false,
            OpeningSongSection::Section(first_sec) => self
                .recorded_sections
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(first_sec))
                .is_some_and(|(_, &(sec_start, _))| {
                    (self.current_loop_offset - sec_start).abs() <= SONG_START_BEAT_EPSILON
                }),
        }
    }

    /// The value a numeric `node.param = value` assignment snaps to when it sits in a timed
    /// `#section` block; `None` means it is top-level static node configuration.
    #[must_use]
    pub(crate) const fn section_snap_value(&self, value: &RuntimeValue) -> Option<f64> {
        match value {
            RuntimeValue::Number(snap_value) if self.current_section_duration.is_some() => {
                Some(*snap_value)
            }
            _ => None,
        }
    }

    fn apply_node_param_or_section_snap(
        &mut self,
        node_id: &str,
        canonical_mod: Option<&str>,
        param_name: String,
        val: &RuntimeValue,
    ) {
        let write_static = if let Some(snap_value) = self.section_snap_value(val) {
            // SPEC §10: `=` inside a section schedules a step snap at that section's start so
            // arrangement revisits (`song { #s1; #s2; #s1 }`) and post-ramp sections restore it,
            // while also writing static `node.params` only when this section opens the song at 0.0.
            schedule_automation(
                node_id,
                &param_name,
                SchedulerAutomationCurve {
                    from: snap_value,
                    to: snap_value,
                    duration_beats: 0.0,
                    curve: CURVE_STEP,
                },
                self.current_loop_offset,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            self.is_at_opening_song_beat()
        } else {
            true
        };
        if write_static {
            self.sync_static_auto_filter_param(node_id, &param_name, val);
            if let Some(node) = self.nodes.get_mut(node_id) {
                if canonical_mod == Some(crate::types::constants::MODULE_DRUM_MACHINE)
                    && matches!(
                        param_name.as_str(),
                        crate::types::constants::PARAM_PITCH | crate::types::constants::PARAM_TUNE
                    )
                {
                    node.params
                        .remove(crate::evaluator::positional_args::DRUM_PITCH_UNIT_HZ_MARKER);
                }
                if canonical_mod == Some(crate::types::constants::MODULE_POLY_SYNTH)
                    && param_name == crate::evaluator::constants::PARAM_DRIVE
                {
                    crate::evaluator::routing_graph::insert_normalized_node_param(
                        crate::types::constants::MODULE_POLY_SYNTH,
                        crate::evaluator::constants::PARAM_DRIVE,
                        val.clone(),
                        false,
                        &mut node.params,
                    );
                } else {
                    Self::set_node_or_plugin_param(node, param_name, val);
                }
            }
        }
    }

    fn set_node_or_plugin_param(
        node: &mut crate::types::AudioNodeConfig,
        param_name: String,
        val: &RuntimeValue,
    ) {
        let is_plugin_node = node.module_type == crate::types::constants::MODULE_VST3
            || node.module_type == crate::types::constants::MODULE_CLAP
            || node.module_type.eq_ignore_ascii_case("Plugin");
        if is_plugin_node
            && let Some(id_num) =
                audio_engine::modules::plugin_host_common::resolve_default_plugin_param_name(
                    &param_name,
                )
        {
            node.params.insert(
                crate::types::constants::PARAM_PARAM_MOD_ID.to_string(),
                serde_json::json!(id_num),
            );
            node.params.insert(format!("p{id_num}"), val.to_json_val());
        }
        if let Some(id_str) = param_name
            .strip_prefix('p')
            .or_else(|| param_name.strip_prefix("param_"))
            && let Ok(id_num) = id_str.parse::<u32>()
        {
            node.params.insert(
                crate::types::constants::PARAM_PARAM_MOD_ID.to_string(),
                serde_json::json!(id_num),
            );
        }
        node.params.insert(param_name, val.to_json_val());
    }

    fn schedule_assigned_pattern_array(&mut self, name: &str, arr: &[RuntimeValue]) {
        let duration_beats = self
            .current_section_duration
            .unwrap_or(8.0 * self.beats_per_bar);
        let bar_len = self.beats_per_bar / self.current_time_scale;
        let step_dur = bar_len / (arr.len() as f64);
        let bar_count = (duration_beats / bar_len).ceil() as usize;
        for bar in 0..bar_count {
            let bar_offset = self.current_loop_offset + (bar as f64) * bar_len;
            for (i, item) in arr.iter().enumerate() {
                let event_time = bar_offset + (i as f64) * step_dur;
                if event_time < self.current_loop_offset + duration_beats {
                    let midi = match item {
                        RuntimeValue::Number(n) => *n,
                        RuntimeValue::Str(s) => {
                            crate::theory::parse_note(s).map_or_else(|| item.as_f64(), |n| n.midi)
                        }
                        _ => item.as_f64(),
                    };
                    if midi > 0.0 {
                        let mut params = HashMap::new();
                        params.insert("note".to_string(), serde_json::json!(midi));
                        params.insert(
                            "duration_beats".to_string(),
                            serde_json::json!(step_dur * 0.85),
                        );
                        params.insert("velocity".to_string(), serde_json::json!(0.85));
                        self.events.push(ScheduledEvent {
                            time_in_beats: event_time,
                            target_id: name.to_string(),
                            event_type: "note_on".to_string(),
                            params,
                            source_spans: alloc::vec::Vec::new(),
                        });
                    }
                }
            }
        }
        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + duration_beats);
    }

    /// Clones an existing track (`src_name`) and its FX chain into `dst_name` and applies
    /// `{ ... }` parameter overrides to `dst_name`'s generator node (`SPEC.md` §8: `kick2 = kick { decay: 80ms }`).
    pub(crate) fn try_clone_track_with_overrides(
        &mut self,
        dst_name: &str,
        src_name: &str,
        config: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> bool {
        let tail_id = match env.get(src_name) {
            Some(RuntimeValue::NodeRef(id)) => id.clone(),
            _ => src_name.to_string(),
        };
        let root_candidate =
            super::routing_graph::find_root_generator(&tail_id, &self.nodes, &self.connections);
        let root_id = if root_candidate == tail_id {
            self.resolve_audio_chain_entry(&tail_id, "")
        } else {
            root_candidate
        };
        let Some(src_node) = self.nodes.get(&root_id).cloned() else {
            return false;
        };
        let is_fx_only_chain = !super::routing_graph::is_generator_module(&src_node.module_type)
            && !src_node.params.contains_key("bus_members");
        if !is_fx_only_chain
            && root_id != dst_name
            && let Some(orig_root) = self.nodes.get_mut(&root_id)
        {
            orig_root.params.insert(
                Self::INTERNAL_CLONE_TEMPLATE_MARKER.to_string(),
                serde_json::Value::Bool(true),
            );
        }
        self.connections
            .retain(|c| c.source_id != dst_name || c.is_modulation);
        self.nodes.insert(
            dst_name.to_string(),
            crate::types::AudioNodeConfig {
                id: dst_name.to_string(),
                module_type: src_node.module_type.clone(),
                params: src_node.params.clone(),
            },
        );
        if let Some(vcfg) = self.voice_configs.get(&root_id).cloned() {
            self.voice_configs.insert(dst_name.to_string(), vcfg);
        }
        let cloned_voice_gain = if self.voice_configs.contains_key(dst_name) {
            self.apply_voice_clone_overrides(dst_name, config, env)
        } else {
            None
        };
        let (prev_dst, cloned_stages, old_to_new) = self.clone_downstream_chain_stages(
            dst_name,
            &root_id,
            &tail_id,
            is_fx_only_chain,
            cloned_voice_gain.as_ref(),
            Self::extract_cloned_stage_stem,
        );
        self.clone_track_modulation_connections(&old_to_new);
        if let Some(cfg) = config {
            let eff_cfg: HashMap<String, Expression> = if self.voice_configs.contains_key(dst_name)
            {
                cfg.iter()
                    .filter(|(k, _)| !Self::is_voice_handled_override_key(k))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            } else {
                cfg.clone()
            };
            if !eff_cfg.is_empty() {
                for (stage_id, stage_cfg) in self.route_fx_chain_override_maps(
                    &cloned_stages,
                    is_fx_only_chain,
                    &eff_cfg,
                    env,
                ) {
                    self.apply_cloned_track_overrides(&stage_id, &prev_dst, &stage_cfg, env);
                }
            }
        }
        if !crate::audio_engine_bridge::is_control_or_utility_module(&src_node.module_type)
            || src_node.module_type == crate::types::constants::MODULE_MIXER
        {
            self.connect_audio_nodes(&prev_dst, crate::types::constants::NODE_OUT);
        }
        let binding_id = if tail_id != root_id && !prev_dst.ends_with(super::AUTO_FILTER_SUFFIX) {
            prev_dst
        } else {
            dst_name.to_string()
        };
        env.set(dst_name.to_string(), RuntimeValue::NodeRef(binding_id));
        super::decibels::clear_binding_db_unit_in_env(dst_name, env);
        true
    }

    pub(crate) fn eval_statement(
        &mut self,
        stmt: &Statement,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let stmt_cow = crate::parser::scoped_kits::maybe_rewrite_stmt(
            stmt,
            env.scoped_kits(),
            Some(&mut self.diagnostics),
        );
        let stmt = stmt_cow.as_ref();
        self.sync_section_harmony_scope(stmt, env);
        if self.check_harmony_is_not_a_track_in_stmt(stmt) {
            return None;
        }
        match stmt {
            Statement::GlobalSetting { setting, value, .. } => {
                self.eval_stmt_global_setting(setting, value, env);
            }
            Statement::Declaration {
                kind,
                name,
                module_type,
                init,
                config,
                loc,
            } => {
                if module_type.is_none()
                    && config.is_none()
                    && let Some(val_expr) = init.as_ref()
                    && (name.eq_ignore_ascii_case("limiter_ceiling")
                        || name.eq_ignore_ascii_case("tuning")
                        || name.eq_ignore_ascii_case("a4_hz"))
                {
                    let key = if name.eq_ignore_ascii_case("limiter_ceiling") {
                        "limiter_ceiling"
                    } else {
                        "tuning"
                    };
                    self.eval_stmt_global_setting(key, val_expr, env);
                    return None;
                }
                let shadow = init.as_ref().and_then(|ex| match ex {
                    Expression::FunctionCall { callee, args, .. } => {
                        let s = args.first().and_then(|a| match a {
                            Expression::StringLiteral { value, .. } => Some(value.clone()),
                            Expression::Identifier { name, .. } => {
                                env.get(name.as_str()).map(RuntimeValue::as_str)
                            }
                            _ => None,
                        })?;
                        super::routing_graph::resolve_external_plugin_constructor(
                            kind,
                            callee,
                            Some(&s),
                        )?;
                        let old = env.get(callee).cloned()?;
                        env.set(callee.clone(), RuntimeValue::Bool(false));
                        Some((callee.clone(), old))
                    }
                    _ => None,
                });
                self.eval_declaration(
                    Declaration {
                        kind,
                        name,
                        module_type: module_type.as_deref(),
                        init: init.as_ref(),
                        config: config.as_ref(),
                        loc,
                    },
                    env,
                );
                if let Some((k, v)) = shadow {
                    env.set(k, v);
                }
                if module_type.is_none()
                    && let Some(val_expr) = init.as_ref()
                {
                    super::decibels::sync_binding_db_unit_in_env(name, val_expr, env);
                } else {
                    super::decibels::clear_binding_db_unit_in_env(name, env);
                }
                if let Some(RuntimeValue::Number(c_db)) = env.get("__limiter_ceiling_db") {
                    self.apply_limiter_ceiling_to_master_nodes(*c_db, false);
                }
                self.apply_pending_macros_for_track(name, env);
            }
            Statement::FunctionDef {
                name, params, body, ..
            } => {
                env.set(
                    name.clone(),
                    RuntimeValue::Function {
                        params: params.clone(),
                        body: body.clone(),
                        lexical_env: Some(alloc::rc::Rc::new(env.clone())),
                    },
                );
            }
            Statement::SynthDef {
                name, params, body, ..
            } => {
                env.set(
                    name.clone(),
                    RuntimeValue::SynthDefinition {
                        name: name.clone(),
                        params: params.clone(),
                        body: body.clone(),
                        lexical_env: Some(alloc::rc::Rc::new(env.clone())),
                    },
                );
            }
            Statement::PresetDef {
                name,
                params,
                body,
                loc,
            } => {
                match body {
                    // Instrument-chain presets reuse the synth-definition machinery: the chain is
                    // wrapped as a single expression-statement body so `Name(...)` calls and
                    // `Name { overrides }` declarations instantiate it exactly like a user synth.
                    PresetBody::Instrument(expr) => {
                        env.set(
                            name.clone(),
                            RuntimeValue::SynthDefinition {
                                name: name.clone(),
                                params: params.clone(),
                                body: alloc::vec![Statement::ExpressionStatement {
                                    expression: expr.clone(),
                                    loc: loc.clone(),
                                }],
                                lexical_env: Some(alloc::rc::Rc::new(env.clone())),
                            },
                        );
                    }
                    // FX-only fragment presets are stored as an ordered method-application list and
                    // replayed on the receiver at use site (`lead.telephone()`, `lead.vintage_phaser(rate: 0.8)`).
                    PresetBody::Fragment(steps) => {
                        let mut stored_steps =
                            Vec::with_capacity(steps.len() + usize::from(!params.is_empty()));
                        if !params.is_empty() {
                            let mut param_defaults = HashMap::new();
                            let mut param_order = Vec::with_capacity(params.len());
                            for (p_name, p_def) in params {
                                param_order.push(Expression::StringLiteral {
                                    value: p_name.clone(),
                                    loc: loc.clone(),
                                });
                                if let Some(def_expr) = p_def {
                                    param_defaults.insert(p_name.clone(), def_expr.clone());
                                }
                            }
                            stored_steps.push(crate::types::FxStep {
                                method: "__preset_params__".to_string(),
                                args: param_order,
                                named_args: param_defaults,
                            });
                        }
                        stored_steps.extend(steps.iter().cloned());
                        let fx_val = RuntimeValue::FxPreset {
                            name: name.clone(),
                            steps: stored_steps,
                        };
                        env.set(name.clone(), fx_val.clone());
                        env.set(format!("__fx_preset__{name}"), fx_val);
                    }
                }
            }
            Statement::LegacyMacroDef { name, body, .. } => {
                env.set(
                    name.clone(),
                    RuntimeValue::Macro {
                        body: alloc::boxed::Box::new(body.clone()),
                    },
                );
            }
            Statement::MacroDef(macro_def) => {
                self.eval_macro_def(macro_def, env);
            }
            Statement::Assignment { target, value, loc } => {
                if let Expression::Identifier { name, .. } = target
                    && let Some(macro_def) = Self::find_macro_def(name, env)
                {
                    if matches!(value, Expression::Sweep { .. }) {
                        self.eval_macro_sweep(&macro_def, value, false, env);
                    } else {
                        let knob_val = self.eval_expression(value, env).as_f64();
                        self.eval_macro_set(&macro_def, knob_val, env);
                    }
                    return None;
                }
                if let Expression::Identifier { name, .. } = target
                    && let Expression::FunctionCall {
                        callee,
                        args,
                        named_args,
                        ..
                    } = value
                    && args.is_empty()
                    && named_args.is_some()
                    && callee
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_lowercase())
                    && self.try_clone_track_with_overrides(
                        name.as_str(),
                        callee,
                        named_args.as_ref(),
                        env,
                    )
                {
                    self.apply_pending_macros_for_track(name.as_str(), env);
                    return None;
                }
                let val = if let Expression::FunctionCall {
                    callee,
                    args,
                    named_args,
                    ..
                } = value
                    && let Some(first_str) = args.first().and_then(|a| match a {
                        Expression::StringLiteral { value, .. } => Some(value.clone()),
                        Expression::Identifier { name, .. } => {
                            env.get(name.as_str()).map(RuntimeValue::as_str)
                        }
                        _ => None,
                    })
                    && super::routing_graph::resolve_external_plugin_constructor(
                        "",
                        callee,
                        Some(&first_str),
                    )
                    .is_some()
                {
                    self.eval_builtin_fallback(
                        callee,
                        &callee.to_ascii_lowercase(),
                        args,
                        named_args.as_ref(),
                        env,
                    )
                } else {
                    self.eval_expression(value, env)
                };
                match target {
                    Expression::Identifier { name, .. } => {
                        if name.eq_ignore_ascii_case("tuning")
                            || name.eq_ignore_ascii_case("a4_hz")
                            || name.eq_ignore_ascii_case("limiter_ceiling")
                        {
                            let key = if name.eq_ignore_ascii_case("limiter_ceiling") {
                                "limiter_ceiling"
                            } else {
                                "tuning"
                            };
                            self.eval_stmt_global_setting(key, value, env);
                            return None;
                        }
                        if let RuntimeValue::NodeRef(ref node_id) = val {
                            if !self.reject_terminal_bound_to_generator(name.as_str(), node_id, loc)
                            {
                                self.bind_generator_result(name.as_str(), node_id, env);
                                super::decibels::clear_binding_db_unit_in_env(name.as_str(), env);
                                if let Some(RuntimeValue::Number(c_db)) =
                                    env.get("__limiter_ceiling_db")
                                {
                                    self.apply_limiter_ceiling_to_master_nodes(*c_db, false);
                                }
                                self.apply_pending_macros_for_track(name.as_str(), env);
                            }
                            return None;
                        }
                        if let RuntimeValue::SynthDefinition {
                            name: ref def_name, ..
                        } = val
                        {
                            let def_lower = def_name.to_ascii_lowercase();
                            let mut temp_env = env.clone();
                            temp_env.set(def_name.clone(), val.clone());
                            if let Some(RuntimeValue::NodeRef(root)) = self.try_eval_user_defined(
                                def_name,
                                &def_lower,
                                &[],
                                None,
                                &mut temp_env,
                            ) {
                                self.bind_generator_result(name.as_str(), &root, env);
                                super::decibels::clear_binding_db_unit_in_env(name.as_str(), env);
                                self.apply_pending_macros_for_track(name.as_str(), env);
                                return None;
                            }
                        }
                        if let Expression::FunctionCall { callee, .. } = value
                            && super::routing_graph::try_materialize_assigned_modulator(
                                callee,
                                name.as_str(),
                                &val,
                                &mut self.nodes,
                            )
                        {
                            env.set(name.to_string(), RuntimeValue::NodeRef(name.to_string()));
                            super::decibels::clear_binding_db_unit_in_env(name.as_str(), env);
                            return None;
                        }
                        if self.nodes.contains_key(name.as_str())
                            && let RuntimeValue::Array(ref arr) = val
                            && !arr.is_empty()
                            && arr.iter().any(|item| match item {
                                RuntimeValue::Number(n) => *n >= 12.0,
                                RuntimeValue::Str(s) => crate::theory::parse_note(s).is_some(),
                                _ => false,
                            })
                        {
                            self.schedule_assigned_pattern_array(name.as_str(), arr);
                            env.set(name.to_string(), RuntimeValue::NodeRef(name.to_string()));
                            super::decibels::clear_binding_db_unit_in_env(name.as_str(), env);
                            return None;
                        }
                        env.set(name.to_string(), val.clone());
                        super::decibels::sync_binding_db_unit_in_env(name.as_str(), value, env);
                    }
                    Expression::MemberAccess {
                        object, property, ..
                    } => {
                        let obj = match self.resolve_device_path(object, env) {
                            Some(device_id) => RuntimeValue::NodeRef(device_id),
                            None => self.eval_expression(object, env),
                        };
                        let (raw_node_id, raw_param_name) = match obj {
                            RuntimeValue::NodeRef(ref id) => (id.clone(), property.clone()),
                            RuntimeValue::ParamTarget {
                                node_id,
                                param_name,
                            } => (node_id, format!("{param_name}.{property}")),
                            _ => (self.eval_expression(object, env).as_str(), property.clone()),
                        };
                        let param_name = if raw_param_name.contains('.') {
                            crate::evaluator::expressions::song_param_query::canonical_param_name(
                                &raw_param_name,
                            )
                            .into_owned()
                        } else {
                            match raw_param_name.trim().to_ascii_lowercase().as_str() {
                                "cut" => "cutoff".to_string(),
                                "res" => "resonance".to_string(),
                                "fb" => "feedback".to_string(),
                                "freq" => "frequency".to_string(),
                                "vol" | "volume" => "gain".to_string(),
                                "drv" => "drive".to_string(),
                                "dec" => "decay".to_string(),
                                "wid" => "width".to_string(),
                                "thresh" => "threshold".to_string(),
                                "round_robin" => "rr_mode".to_string(),
                                _ => raw_param_name,
                            }
                        };
                        let node_id =
                            self.resolve_member_param_node(object, &raw_node_id, &param_name);
                        let has_auto_filter = self.nodes.contains_key(&format!(
                            "{node_id}{}",
                            crate::evaluator::AUTO_FILTER_SUFFIX
                        ));
                        let param_name = if param_name.eq_ignore_ascii_case("drive")
                            && has_auto_filter
                        {
                            crate::evaluator::constants::PARAM_DRIVE.to_string()
                        } else if let Some(node) = self.nodes.get(&node_id) {
                            let canonical = crate::audio_engine_bridge::resolve_canonical_module(
                                &node.module_type,
                            );
                            let eff_raw =
                                crate::evaluator::positional_args::resolve_reverb_time_decay_key(
                                    &canonical,
                                    &param_name,
                                    value,
                                );
                            let resolved = crate::audio_engine_bridge::resolve_parameter_name(
                                &canonical, eff_raw,
                            );
                            if resolved == eff_raw
                                && eff_raw.eq_ignore_ascii_case("dur")
                                && crate::evaluator::routing_graph::module_aliases_dur_to_length(
                                    &canonical,
                                )
                            {
                                "length".to_string()
                            } else {
                                resolved
                            }
                        } else {
                            param_name
                        };
                        let canonical_mod_opt = self.nodes.get(&node_id).map(|n| {
                            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                        });
                        let val = if let Some(mod_type) =
                            self.nodes.get(&node_id).map(|n| n.module_type.as_str())
                            && let Some(converted) =
                                self.unit_converted_param_literal(mod_type, &param_name, value, env)
                        {
                            converted
                        } else if let Some(ref canonical_mod) = canonical_mod_opt
                            && matches!(
                                canonical_mod.as_str(),
                                crate::types::constants::MODULE_DRUM_MACHINE
                                    | crate::types::constants::MODULE_POLY_SYNTH
                            )
                            && matches!(
                                param_name.rsplit('.').next().unwrap_or(param_name.as_str()),
                                crate::types::constants::PARAM_PITCH
                                    | crate::types::constants::PARAM_TUNE
                            )
                            && let RuntimeValue::Number(raw_num) = val
                        {
                            RuntimeValue::Number(self.normalize_drum_ramp_endpoint(
                                &node_id,
                                canonical_mod,
                                &param_name,
                                value,
                                raw_num,
                            ))
                        } else if self.current_section_duration.is_some()
                            && let Some(ref canonical_mod) = canonical_mod_opt
                            && let Some(enum_num) =
                                crate::evaluator::routing_graph::resolve_section_symbolic_enum_param(
                                    canonical_mod,
                                    &param_name,
                                    &val,
                                )
                        {
                            RuntimeValue::Number(enum_num)
                        } else {
                            val
                        };
                        if matches!(value, Expression::Sweep { .. }) {
                            let ev_start = self.events.len();
                            let has_exp_curve = Self::sweep_expr_has_explicit_curve(value);
                            if self
                                .try_eval_arrow_sweep(
                                    object,
                                    &param_name.to_ascii_lowercase(),
                                    &raw_node_id,
                                    core::slice::from_ref(value),
                                    None,
                                    env,
                                )
                                .is_some()
                            {
                                if has_exp_curve {
                                    self.mark_scheduled_automations_explicit_curve(ev_start);
                                }
                                return None;
                            }
                        }
                        if let RuntimeValue::Array(ref arr) = val {
                            if !arr.is_empty() {
                                let duration_beats = self.current_section_duration.unwrap_or(16.0);
                                let step_dur = 4.0 / (arr.len() as f64) / self.current_time_scale;
                                let bar_count = (duration_beats / (4.0 / self.current_time_scale))
                                    .ceil()
                                    as usize;
                                for bar in 0..bar_count {
                                    let bar_offset = self.current_loop_offset
                                        + (bar as f64) * (4.0 / self.current_time_scale);
                                    for (i, item) in arr.iter().enumerate() {
                                        let event_time = bar_offset + (i as f64) * step_dur;
                                        if event_time < self.current_loop_offset + duration_beats {
                                            let p_val = match item {
                                                RuntimeValue::Number(n) => *n,
                                                RuntimeValue::Str(s) => {
                                                    crate::theory::parse_note(s).map_or_else(
                                                        || s.parse::<f64>().unwrap_or(0.0),
                                                        |n| n.freq,
                                                    )
                                                }
                                                _ => item.as_f64(),
                                            };
                                            let mut params = HashMap::new();
                                            params.insert(
                                                param_name.clone(),
                                                serde_json::json!(p_val),
                                            );
                                            params.insert(
                                                "curve".to_string(),
                                                serde_json::json!("step"),
                                            );
                                            params.insert(
                                                "duration".to_string(),
                                                serde_json::json!(step_dur),
                                            );
                                            self.events.push(ScheduledEvent {
                                                time_in_beats: event_time,
                                                target_id: node_id.clone(),
                                                event_type: EVENT_AUTOMATE.to_string(),
                                                params,
                                                source_spans: alloc::vec::Vec::new(),
                                            });
                                        }
                                    }
                                }
                                self.current_loop_duration = self
                                    .current_loop_duration
                                    .max(self.current_loop_offset + duration_beats);
                            }
                        } else {
                            self.apply_node_param_or_section_snap(
                                &node_id,
                                canonical_mod_opt.as_deref(),
                                param_name,
                                &val,
                            );
                        }
                    }
                    Expression::MethodCall { .. } => {
                        let target_val = self.eval_expression(target, env);
                        if let RuntimeValue::ParamTarget {
                            node_id,
                            param_name,
                        } = target_val
                        {
                            let val = self.eval_expression(value, env);
                            self.apply_node_param_or_section_snap(&node_id, None, param_name, &val);
                        }
                    }
                    _ => {}
                }
            }
            Statement::PipeStatement {
                source,
                operator,
                destination,
                chain,
                loc,
            } => {
                let prev_loc = self.current_call_loc.clone();
                if loc.line > 0 {
                    self.current_call_loc = loc.clone();
                }
                if chain.is_empty() {
                    self.eval_pipe_hop(source, operator, destination, env);
                } else {
                    self.eval_pipe_chain(chain, env);
                }
                self.current_call_loc = prev_loc;
            }
            Statement::LoopStatement { duration, body, .. } => {
                let prev_offset = self.current_loop_offset;
                let prev_dur = self.current_loop_duration;
                let prev_sec_dur = self.current_section_duration;

                match duration {
                    Expression::FunctionCall { callee, args, .. }
                        if matches!(
                            callee.to_ascii_lowercase().as_str(),
                            "section"
                                | "sec"
                                | "sect"
                                | "part"
                                | "scene"
                                | "verse"
                                | "drop"
                                | "intro"
                                | "outro"
                                | "bridge"
                                | "breakdown"
                                | "break"
                                | "build"
                        ) =>
                    {
                        let sec_dur = if let Some(e) = args.get(1) {
                            self.eval_expression(e, env).as_f64()
                        } else if let Some(e) = args.first() {
                            let v = self.eval_expression(e, env);
                            if let RuntimeValue::Number(n) = v {
                                n
                            } else {
                                32.0
                            }
                        } else {
                            32.0
                        };
                        if sec_dur > 0.0 {
                            self.current_section_duration = Some(sec_dur);
                            self.current_loop_duration = sec_dur;
                        }
                    }
                    Expression::FunctionCall { callee, args, .. }
                        if callee.eq_ignore_ascii_case("at") =>
                    {
                        let start_beat = if let Some(e) = args.first() {
                            self.eval_expression(e, env).as_f64()
                        } else {
                            0.0
                        };
                        self.current_loop_offset = prev_offset + start_beat;
                    }
                    _ => {
                        let dur_val = self.eval_expression(duration, env);
                        let dur = dur_val.as_f64();
                        if dur > 0.0 {
                            self.current_loop_duration = dur;
                            self.current_section_duration =
                                Some(prev_sec_dur.map_or(dur, |sec_dur| sec_dur.max(dur)));
                        }
                    }
                }

                for child in body {
                    self.eval_statement(child, env);
                }

                self.current_loop_offset = prev_offset;
                self.current_loop_duration = prev_dur;
                self.current_section_duration = prev_sec_dur;
            }
            Statement::ExpressionStatement { expression, .. } => {
                if let Expression::ParamLock { target, params, .. } = expression
                    && let Expression::Identifier { name, .. } = target.as_ref()
                    && name.eq_ignore_ascii_case("limiter_ceiling")
                {
                    let expr = params.get("duration").cloned().unwrap_or_else(|| {
                        Expression::NumberLiteral {
                            value: -1.0,
                            unit: Some("db".to_string()),
                            loc: expression.location().clone(),
                        }
                    });
                    self.eval_stmt_global_setting("limiter_ceiling", &expr, env);
                    return None;
                }
                let ev_start = self.events.len();
                let member_exp_curve = Self::sweep_expr_has_explicit_curve(expression);
                if let Some(val) = self.try_eval_member_arrow_sweep(expression, env) {
                    if member_exp_curve {
                        self.mark_scheduled_automations_explicit_curve(ev_start);
                    }
                    return Some(val);
                }
                if self.current_section_duration.is_some()
                    && let Expression::MethodCall {
                        object,
                        method,
                        args,
                        named_args,
                        ..
                    } = expression
                    && args.iter().any(|a| matches!(a, Expression::Sweep { .. }))
                {
                    let method_lower = method.to_ascii_lowercase();
                    if !matches!(
                        method_lower.as_str(),
                        "play"
                            | "vel"
                            | "velocity"
                            | "swell"
                            | "crescendo"
                            | "decrescendo"
                            | "fade_vel"
                            | "morph"
                    ) {
                        let has_exp_curve =
                            Self::method_sweep_has_explicit_curve(args, named_args.as_ref());
                        let obj = match self.resolve_device_path(object, env) {
                            Some(device_id) => RuntimeValue::NodeRef(device_id),
                            None => self.eval_expression(object, env),
                        };
                        let target_id = match obj {
                            RuntimeValue::NodeRef(id) => id,
                            RuntimeValue::ParamTarget { node_id, .. } => node_id,
                            other => other.as_str(),
                        };
                        let sweep_ev_start = self.events.len();
                        if let Some(val) = self.try_eval_arrow_sweep(
                            object,
                            &method_lower,
                            &target_id,
                            args,
                            named_args.as_ref(),
                            env,
                        ) {
                            if has_exp_curve {
                                self.mark_scheduled_automations_explicit_curve(sweep_ev_start);
                            }
                            return Some(val);
                        }
                    }
                }
                let val = self.eval_expression(expression, env);
                return Some(val);
            }
            Statement::Return { value, .. } => {
                let ret_val = if let Some(expr) = value {
                    self.eval_expression(expr, env)
                } else {
                    RuntimeValue::Bool(true)
                };
                return Some(ret_val);
            }
            Statement::ModuleDef { name, body, .. } => {
                self.eval_module_def(name, body, env);
            }
            Statement::Use {
                source,
                items,
                alias,
                loc,
            } => {
                self.eval_use_statement(source, items.as_deref(), alias.as_deref(), loc, env);
            }
            Statement::AliasDirective {
                canonical, aliases, ..
            } => {
                for a in aliases {
                    env.set_alias(canonical, a);
                }
            }
            Statement::UseSamplePack { name, source, .. } => {
                env.register_sample_pack(name.to_ascii_lowercase(), source.clone());
            }
            Statement::TestBlock { .. } => {
                // Test blocks are handled by the test runner engine.
            }
            Statement::Song(song_block) => {
                self.eval_song_block(song_block, env);
            }
            Statement::Mix(mix_block) => {
                self.eval_mix_block(mix_block, env);
            }
            Statement::Live(live_block) => {
                let resolved = self.resolve_live_block_sections(live_block, env);
                self.eval_live_block(&resolved, env);
            }
            Statement::Harmony { pattern, .. } => {
                self.eval_harmony_timeline(core::slice::from_ref(pattern), env);
            }
        }
        None
    }

    #[must_use]
    fn resolve_live_block_sections(
        &self,
        block: &crate::ast::LiveBlock,
        env: &Environment,
    ) -> crate::ast::LiveBlock {
        let is_known = |k: &str| {
            self.recorded_sections
                .keys()
                .any(|s| s.eq_ignore_ascii_case(k))
        };
        let mut resolved = block.clone();
        for row in &mut resolved.rows {
            row.section = Self::resolve_imported_section_key(&row.section, is_known, env);
            if let crate::ast::FollowTarget::Section(ref mut tgt) = row.then {
                *tgt = Self::resolve_imported_section_key(tgt, is_known, env);
            }
        }
        resolved
    }

    /// Extends zero-duration section `bpm` restore automation events so their `end_beat` spans
    /// until the next `bpm` automation event or `max_end_beat` (`ML.4`).
    pub(crate) fn finalize_section_bpm_restore_events(&mut self, max_end_beat: f64) {
        self.prune_idle_clone_template_terminal_wires();
        let mut bpm_starts: Vec<f64> = self
            .events
            .iter()
            .filter(|ev| {
                ev.event_type == EVENT_AUTOMATE
                    && ev.params.get(PARAM_PARAMETER_KEY).and_then(|v| v.as_str()) == Some(KW_BPM)
            })
            .map(|ev| ev.time_in_beats)
            .collect();
        bpm_starts.sort_by(|a, b| a.total_cmp(b));
        bpm_starts.dedup_by(|a, b| (*a - *b).abs() < SONG_START_BEAT_EPSILON);

        for ev in &mut self.events {
            if ev.event_type == EVENT_AUTOMATE
                && ev.params.get(PARAM_PARAMETER_KEY).and_then(|v| v.as_str()) == Some(KW_BPM)
                && let Some(eb) = ev
                    .params
                    .get(PARAM_END_BEAT)
                    .and_then(serde_json::Value::as_f64)
                && (eb - ev.time_in_beats).abs() < SONG_START_BEAT_EPSILON
            {
                let next_start = bpm_starts
                    .iter()
                    .copied()
                    .find(|&s| s > ev.time_in_beats + SONG_START_BEAT_EPSILON)
                    .unwrap_or(max_end_beat)
                    .max(ev.time_in_beats);
                ev.params
                    .insert(PARAM_END_BEAT.to_string(), serde_json::json!(next_start));
            }
        }
    }

    #[must_use]
    pub(crate) fn sweep_expr_has_explicit_curve(expr: &Expression) -> bool {
        match expr {
            Expression::Sweep { from, curve, .. } => {
                curve.is_some() || Self::sweep_expr_has_explicit_curve(from)
            }
            _ => false,
        }
    }

    #[must_use]
    pub(crate) fn method_sweep_has_explicit_curve(
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
    ) -> bool {
        args.iter().any(Self::sweep_expr_has_explicit_curve)
            || args
                .iter()
                .any(|a| matches!(a, Expression::SymbolTag { .. }))
            || named_args.is_some_and(|n| n.contains_key("curve"))
    }

    pub(crate) fn mark_scheduled_automations_explicit_curve(&mut self, ev_start: usize) {
        if ev_start >= self.events.len() {
            return;
        }
        for ev in &mut self.events[ev_start..] {
            if ev.event_type == EVENT_AUTOMATE {
                ev.params.insert(
                    crate::automation_shape::PARAM_EXPLICIT_CURVE.to_string(),
                    serde_json::Value::Bool(true),
                );
            }
        }
    }
}

mod directives;
