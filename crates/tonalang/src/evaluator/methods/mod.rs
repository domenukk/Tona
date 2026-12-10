//! Method call evaluation on audio nodes and values for `Tona`.

pub mod array_transforms;
pub mod automation;
mod ducking;
pub(crate) mod patterns;
pub mod performance;
pub mod sampler;
pub mod sequencing;

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        Evaluator,
        constants::{
            CALLEE_AUTOMATE, DEFAULT_VELOCITY, EVENT_AUTOMATE, METHOD_CHORDS, METHOD_DOCUMENTATION,
            METHOD_MELODY, METHOD_MUTE, METHOD_RIFF, METHOD_SOLO, METHOD_STAB, PARAM_GAIN,
            PARAM_MUTED, PARAM_SOLOED, PARAM_VOL, PARAM_VOLUME, SEVERITY_ERROR,
        },
        events_scheduling, routing_graph, theory_melody,
        values::{Environment, RuntimeValue},
    },
    types::Expression,
};

impl Evaluator {
    pub fn eval_method_call(
        &mut self,
        object: &Expression,
        method: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        // Capture the call site before evaluating the receiver: a chained receiver (e.g.
        // `a.b().c(...)`) would otherwise overwrite `current_call_loc` with the inner call.
        let call_loc = self.current_call_loc.clone();
        let obj = self.eval_expression(object, env);
        // Restore so downstream sequencing/automation diagnostics point at THIS call.
        self.current_call_loc = call_loc.clone();
        if method == crate::parser::CALL_INVOKE_METHOD {
            if let Some(res) = self.eval_user_callable("", obj, args, named_args, env, None) {
                return res;
            }
            let loc = if call_loc.line > 0 {
                &call_loc
            } else {
                object.location()
            };
            self.emit_strict_diag(
                "Cannot invoke non-callable value as a function.".to_string(),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
            return RuntimeValue::Number(0.0);
        }
        if method == crate::parser::ARRAY_INDEX_METHOD {
            return self.eval_array_index_postfix(&obj, object.location(), &call_loc, args, env);
        }
        let method_lower = method.to_ascii_lowercase();

        if method_lower == "from_sample" {
            let receiver_name = match object {
                Expression::Identifier { name, .. } => Some(name.as_str()),
                _ => match &obj {
                    RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => Some(s.as_str()),
                    _ => None,
                },
            };
            if receiver_name.is_some_and(|r| r.eq_ignore_ascii_case("Wavetable")) {
                let node_id = format!("wavetable_{}", self.nodes.len());
                let mut params = HashMap::new();
                if let Some(sample_arg) = args.first().or_else(|| {
                    named_args.and_then(|n| {
                        n.get("sample")
                            .or_else(|| n.get("path"))
                            .or_else(|| n.get("source"))
                            .or_else(|| n.get("file"))
                    })
                }) {
                    let s_val = self.eval_expression(sample_arg, env);
                    if let RuntimeValue::Str(s) = s_val {
                        params.insert("sample".to_string(), serde_json::json!(s));
                    }
                }
                if let Some(n_args) = named_args {
                    for (k, v) in n_args {
                        let val = self.eval_expression(v, env);
                        match k.as_str() {
                            "frame_size" | "custom_table_size" | "table_size" | "size" => {
                                params.insert("custom_table_size".to_string(), val.to_json_val());
                            }
                            "window" => {
                                if let RuntimeValue::Str(ref s) = val {
                                    if let Some(w_id) =
                                        crate::audio_engine_bridge::instrument_params::encode_wavetable_window_id(s)
                                    {
                                        params.insert("window".to_string(), serde_json::json!(w_id));
                                    } else {
                                        params.insert("window".to_string(), val.to_json_val());
                                    }
                                } else {
                                    params.insert("window".to_string(), val.to_json_val());
                                }
                            }
                            "morph" | "spectral_morph" => {
                                if let RuntimeValue::Str(ref s) = val {
                                    let s_lower = s.trim_start_matches('#').to_ascii_lowercase();
                                    if s_lower == "spectral" {
                                        params.insert(
                                            "spectral_morph".to_string(),
                                            serde_json::json!(1.0),
                                        );
                                    } else if s_lower == "linear" {
                                        params.insert(
                                            "spectral_morph".to_string(),
                                            serde_json::json!(0.0),
                                        );
                                    } else {
                                        params.insert(k.clone(), val.to_json_val());
                                    }
                                } else {
                                    params.insert(k.clone(), val.to_json_val());
                                }
                            }
                            _ => {
                                params.insert(k.clone(), val.to_json_val());
                            }
                        }
                    }
                }
                self.nodes.insert(
                    node_id.clone(),
                    crate::types::AudioNodeConfig {
                        id: node_id.clone(),
                        module_type: crate::types::constants::MODULE_WAVETABLE.to_string(),
                        params,
                    },
                );
                self.connect_audio_nodes(&node_id, crate::types::constants::NODE_MASTER);
                return RuntimeValue::NodeRef(node_id);
            }
        }

        if let RuntimeValue::Module(ref mod_env) = obj {
            if let Some(val) = mod_env.get(method).cloned()
                && let Some(res) =
                    self.eval_user_callable(method, val, args, named_args, env, Some(mod_env))
            {
                return res;
            }
            let loc = self.current_call_loc.clone();
            self.diagnostics.push(crate::types::Diagnostic::new(
                alloc::format!("Method '{method}' not found in module"),
                loc.line,
                loc.column,
                crate::types::constants::SEVERITY_WARNING,
            ));
            return RuntimeValue::Str(method.to_string());
        }

        if let RuntimeValue::Array(ref arr) = obj {
            self.validate_pattern_transform_args(&method_lower, args, named_args);
            if let Some(result) =
                self.eval_array_method_call(arr, &method_lower, args, named_args, env)
            {
                return result;
            }
            self.diagnostics.push(crate::types::Diagnostic::new(
                alloc::format!("Unknown array method '.{method}()'"),
                self.current_call_loc.line.max(1),
                self.current_call_loc.column.max(1),
                crate::types::constants::SEVERITY_ERROR,
            ));
            return obj;
        }

        // SPEC §0.5: a scalar note/number is the degenerate single-step pattern, so a transform
        // (`.fast`, `.reverse`, `.rotate`, …) should compose on it exactly as on a bracketed
        // pattern — `(C3 + 2).fast(2)` behaves like `[C3 + 2].fast(2)` rather than erroring with an
        // "unrecognized method" diagnostic and emitting zero events. This only fires for genuine
        // array transforms; for any other method `eval_array_method_call` returns `None` and we
        // fall through to normal node handling.
        if matches!(obj, RuntimeValue::Str(_) | RuntimeValue::Number(_))
            && let Some(result) = self.eval_array_method_call(
                core::slice::from_ref(&obj),
                &method_lower,
                args,
                named_args,
                env,
            )
        {
            return result;
        }

        let inject_role_gain = !self.automix_off;
        let target_id = if let RuntimeValue::NodeRef(ref id) = obj {
            id.clone()
        } else if let RuntimeValue::ParamTarget { ref node_id, .. } = obj {
            node_id.clone()
        } else {
            let name_opt = match object {
                Expression::Identifier { name, .. } => Some(name.as_str()),
                Expression::NoteLiteral { note, .. } => Some(note.as_str()),
                Expression::MemberAccess {
                    object: inner_obj, ..
                } => match &**inner_obj {
                    Expression::Identifier { name, .. } => Some(name.as_str()),
                    Expression::NoteLiteral { note, .. } => Some(note.as_str()),
                    _ => None,
                },
                _ => None,
            };
            if let Some(name) = name_opt {
                routing_graph::ensure_node_provisioned(
                    name,
                    &mut self.nodes,
                    &mut self.connections,
                    inject_role_gain,
                )
            } else {
                "default_synth".to_string()
            }
        };

        let is_synthetic_juxtaposition_play =
            method_lower == "play" && call_loc == *object.location();
        if is_synthetic_juxtaposition_play {
            self.mark_track_sequenced(&target_id);
        }
        if !is_synthetic_juxtaposition_play
            && let Some(&(_, template)) = crate::evaluator::constants::REMOVED_METHODS
                .iter()
                .find(|&&(m, _)| m.eq_ignore_ascii_case(&method_lower))
        {
            let replacement = template.replace("track", &target_id);
            let line = call_loc.line.max(1);
            let col = call_loc.column.max(1);
            if !self.diagnostics.iter().any(|d| {
                d.line == line
                    && d.column == col
                    && d.code == Some(crate::types::DiagnosticCode::RemovedSpelling)
            }) {
                self.emit_removed_spelling_diag(
                    format!(
                        "RemovedSpelling: '.{method}()' is removed per SPEC.md Appendix B; use '{replacement}' instead."
                    ),
                    line,
                    col,
                    replacement.clone(),
                    format!("use '{replacement}'"),
                );
            }
        }

        if method_lower == METHOD_MUTE || method_lower == "unmute" {
            let mute_val = if method_lower == "unmute" {
                false
            } else if let Some(expr) = args.first().or_else(|| {
                named_args.and_then(|n| n.get(PARAM_MUTED).or_else(|| n.get(METHOD_MUTE)))
            }) {
                match self.eval_expression(expr, env) {
                    RuntimeValue::Bool(b) => b,
                    RuntimeValue::Number(n) => n >= 0.5,
                    RuntimeValue::Str(s) => !matches!(
                        s.trim()
                            .trim_start_matches('#')
                            .to_ascii_lowercase()
                            .as_str(),
                        "false" | "off" | "0"
                    ),
                    _ => true,
                }
            } else {
                true
            };
            let root_id =
                routing_graph::find_root_generator(&target_id, &self.nodes, &self.connections);
            if mute_val {
                if let Some(sec_dur) = self.current_section_duration {
                    let sec_start = self.current_loop_offset;
                    let sec_end = sec_start + sec_dur;
                    self.events.retain(|e| {
                        let is_target = e.target_id == target_id || e.target_id == root_id;
                        !(is_target
                            && e.time_in_beats >= sec_start - 1e-6
                            && e.time_in_beats < sec_end - 1e-6)
                    });
                } else {
                    if let Some(node) = self.nodes.get_mut(&target_id) {
                        node.params
                            .insert(PARAM_MUTED.to_string(), serde_json::json!(true));
                    }
                    if root_id != target_id
                        && let Some(root_node) = self.nodes.get_mut(&root_id)
                    {
                        root_node
                            .params
                            .insert(PARAM_MUTED.to_string(), serde_json::json!(true));
                    }
                    self.events
                        .retain(|e| e.target_id != target_id && e.target_id != root_id);
                }
            } else {
                if let Some(node) = self.nodes.get_mut(&target_id) {
                    node.params
                        .insert(PARAM_MUTED.to_string(), serde_json::json!(false));
                }
                if root_id != target_id
                    && let Some(root_node) = self.nodes.get_mut(&root_id)
                {
                    root_node
                        .params
                        .insert(PARAM_MUTED.to_string(), serde_json::json!(false));
                }
            }
            return RuntimeValue::NodeRef(target_id);
        }

        if method_lower == METHOD_SOLO || method_lower == "unsolo" {
            let solo_val = if method_lower == "unsolo" {
                false
            } else if let Some(expr) = args.first().or_else(|| {
                named_args.and_then(|n| n.get(PARAM_SOLOED).or_else(|| n.get(METHOD_SOLO)))
            }) {
                match self.eval_expression(expr, env) {
                    RuntimeValue::Bool(b) => b,
                    RuntimeValue::Number(n) => n >= 0.5,
                    RuntimeValue::Str(s) => !matches!(
                        s.trim()
                            .trim_start_matches('#')
                            .to_ascii_lowercase()
                            .as_str(),
                        "false" | "off" | "0"
                    ),
                    _ => true,
                }
            } else {
                true
            };
            if let Some(node) = self.nodes.get_mut(&target_id) {
                node.params
                    .insert(PARAM_SOLOED.to_string(), serde_json::json!(solo_val));
            }
            if solo_val {
                let root_id =
                    routing_graph::find_root_generator(&target_id, &self.nodes, &self.connections);
                self.events.retain(|e| {
                    e.target_id == target_id
                        || e.target_id == root_id
                        || e.event_type == EVENT_AUTOMATE
                });
            }
            return RuntimeValue::NodeRef(target_id);
        }

        if method_lower == "param" {
            let is_plugin_node = self.nodes.get(&target_id).is_some_and(|n| {
                n.module_type == crate::types::constants::MODULE_VST3
                    || n.module_type == crate::types::constants::MODULE_CLAP
                    || n.module_type.eq_ignore_ascii_case("Plugin")
            });
            let param_key = if let Some(first_arg) = args.first() {
                let v = self.eval_expression(first_arg, env);
                match v {
                    RuntimeValue::Number(n) => format!("p{}", n as i64),
                    RuntimeValue::Str(s) => {
                        let trimmed = s.trim();
                        if let Some(id) =
                            audio_engine::modules::plugin_host_common::resolve_default_plugin_param_name(
                                trimmed,
                            )
                        {
                            format!("p{id}")
                        } else if trimmed.chars().all(|c| c.is_ascii_digit()) && !trimmed.is_empty()
                        {
                            format!("p{trimmed}")
                        } else {
                            trimmed.to_string()
                        }
                    }
                    other => other.as_str(),
                }
            } else {
                "p0".to_string()
            };

            let resolved_id = param_key
                .strip_prefix('p')
                .or_else(|| param_key.strip_prefix("param_"))
                .and_then(|s| match s.parse::<u32>() {
                    Ok(id) => Some(id),
                    Err(err) => {
                        tracing::debug!(error = %err, param = %param_key, "Non-numeric p/param_ suffix");
                        None
                    }
                })
                .or_else(|| {
                    if is_plugin_node {
                        audio_engine::modules::plugin_host_common::resolve_default_plugin_param_name(
                            &param_key,
                        )
                    } else {
                        None
                    }
                });

            if let Some(id_num) = resolved_id
                && let Some(node) = self.nodes.get_mut(&target_id)
            {
                node.params.insert(
                    crate::types::constants::PARAM_PARAM_MOD_ID.to_string(),
                    serde_json::json!(id_num),
                );
            }

            let explicit_val = args.get(1).or_else(|| {
                named_args.and_then(|na| {
                    na.get("val")
                        .or_else(|| na.get("value"))
                        .or_else(|| na.get("to"))
                })
            });
            let has_automation_range = named_args.is_some_and(|na| {
                na.contains_key("from") || na.contains_key("dur") || na.contains_key("duration")
            });

            let resolved_target = self.resolve_member_param_node(object, &target_id, &param_key);
            if has_automation_range {
                let param_obj = RuntimeValue::ParamTarget {
                    node_id: resolved_target.clone(),
                    param_name: param_key,
                };
                return self.eval_auto_ramp(
                    &resolved_target,
                    &param_obj,
                    &args[1..],
                    named_args,
                    env,
                );
            } else if let Some(val_expr) = explicit_val {
                let val = self.eval_expression(val_expr, env);
                if let Some(snap_val) = self.section_snap_value(&val) {
                    events_scheduling::schedule_automation(
                        &resolved_target,
                        &param_key,
                        events_scheduling::AutomationCurve {
                            from: snap_val,
                            to: snap_val,
                            duration_beats: 0.0,
                            curve: crate::types::constants::CURVE_STEP,
                        },
                        self.current_loop_offset,
                        &mut self.events,
                        &mut self.current_loop_duration,
                    );
                } else if let Some(node) = self.nodes.get_mut(&resolved_target) {
                    node.params.insert(param_key, val.to_json_val());
                }
                return RuntimeValue::NodeRef(target_id);
            }

            return RuntimeValue::ParamTarget {
                node_id: resolved_target,
                param_name: param_key,
            };
        }

        if matches!(method_lower.as_str(), "with" | "clone" | "derive") {
            let cloned_config = if let Some(orig) = self.nodes.get(&target_id) {
                orig.clone()
            } else {
                return RuntimeValue::NodeRef(target_id);
            };
            let mut new_params = cloned_config.params;
            if let Some(n_args) = named_args {
                for (k, v) in n_args {
                    let val = self.eval_expression(v, env);
                    new_params.insert(k.clone(), val.to_json_val());
                }
            }
            let clone_id = format!("{target_id}_clone_{}", self.nodes.len());
            self.nodes.insert(
                clone_id.clone(),
                crate::types::AudioNodeConfig {
                    id: clone_id.clone(),
                    module_type: cloned_config.module_type,
                    params: new_params,
                },
            );
            let mut out_conns = Vec::new();
            for c in &self.connections {
                if c.source_id == target_id {
                    let mut new_c = c.clone();
                    new_c.source_id.clone_from(&clone_id);
                    out_conns.push(new_c);
                }
            }
            if out_conns.is_empty() {
                out_conns.push(crate::types::AudioConnection {
                    source_id: clone_id.clone(),
                    source_port: None,
                    target_id: "master".to_string(),
                    is_modulation: false,
                    target_param: None,
                    mod_amount: None,
                    mod_offset: None,
                    mod_via: None,
                });
            }
            self.connections.extend(out_conns);
            return RuntimeValue::NodeRef(clone_id);
        }

        if method_lower == "record" {
            const DEFAULT_LOOPER_BARS: f64 = 2.0;
            const MIN_LOOPER_REC_BEATS: f64 = 0.25;
            const REC_START_ZERO_EPS: f64 = 1.0e-6;
            const GATE_ON: f64 = 1.0;
            const GATE_OFF: f64 = 0.0;

            let has_out_wire = self
                .connections
                .iter()
                .any(|c| c.source_id == target_id && !c.is_modulation && c.target_param.is_none());
            if !has_out_wire {
                self.connections.push(crate::types::AudioConnection::audio(
                    &target_id,
                    crate::evaluator::constants::NODE_OUT,
                ));
            }
            if let Some(src_arg) = args.first() {
                let src_val = self.eval_expression(src_arg, env);
                if let RuntimeValue::NodeRef(ref src_id) = src_val {
                    let src_tail =
                        routing_graph::find_chain_tail(src_id, &self.nodes, &self.connections);
                    if src_tail != target_id
                        && !self.connections.iter().any(|c| {
                            c.source_id == src_tail
                                && c.target_id == target_id
                                && !c.is_modulation
                                && c.target_param.is_none()
                        })
                    {
                        self.connections
                            .push(crate::types::AudioConnection::audio(&src_tail, &target_id));
                    }
                }
            }
            let looper_bars = self
                .nodes
                .get(&target_id)
                .and_then(|n| n.params.get("bars"))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(DEFAULT_LOOPER_BARS)
                .max(MIN_LOOPER_REC_BEATS);
            let rec_start = self.current_loop_offset;
            let rec_dur = self
                .current_section_duration
                .unwrap_or(looper_bars * self.beats_per_bar)
                .max(MIN_LOOPER_REC_BEATS);
            if let Some(node) = self.nodes.get_mut(&target_id) {
                let initial_rec = if rec_start <= REC_START_ZERO_EPS {
                    GATE_ON
                } else {
                    GATE_OFF
                };
                node.params
                    .insert("record".to_string(), serde_json::json!(initial_rec));
                node.params
                    .entry("play".to_string())
                    .or_insert_with(|| serde_json::json!(GATE_ON));
            }
            events_scheduling::schedule_automation(
                &target_id,
                "record",
                events_scheduling::AutomationCurve {
                    from: GATE_ON,
                    to: GATE_ON,
                    duration_beats: 0.0,
                    curve: crate::types::constants::CURVE_STEP,
                },
                rec_start,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            events_scheduling::schedule_automation(
                &target_id,
                "record",
                events_scheduling::AutomationCurve {
                    from: GATE_OFF,
                    to: GATE_OFF,
                    duration_beats: 0.0,
                    curve: crate::types::constants::CURVE_STEP,
                },
                rec_start + rec_dur,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return RuntimeValue::NodeRef(target_id);
        }

        if matches!(method_lower.as_str(), "duck" | "sidechain") {
            return self.eval_duck_or_sidechain_method(target_id, args, named_args, env);
        }

        if method_lower == "harmonize" {
            let (intervals, root_opt, scale_opt) =
                theory_melody::parse_harmonize_intervals(args, named_args, env, &mut |e, env| {
                    self.eval_expression(e, env)
                });
            let root = root_opt.unwrap_or_else(|| self.root.clone());
            let scale = scale_opt.unwrap_or_else(|| self.scale.clone());
            theory_melody::harmonize_scheduled_events(
                &target_id,
                &intervals,
                &root,
                &scale,
                &mut self.events,
            );
            return RuntimeValue::NodeRef(target_id);
        }

        if method_lower == "humanize" {
            let (timing_beats, vel_spread) = self.parse_humanize_args(args, named_args, env);
            let root_id =
                routing_graph::find_root_generator(&target_id, &self.nodes, &self.connections);
            let window = theory_melody::humanizer::HumanizeWindow {
                floor_beat: self.current_loop_offset,
                ceiling_beat: self
                    .current_section_duration
                    .map(|dur| self.current_loop_offset + dur),
            };
            theory_melody::humanizer::humanize_scheduled_events_in_window(
                &root_id,
                timing_beats,
                vel_spread,
                self.bpm,
                window,
                &mut self.events,
            );
            return RuntimeValue::NodeRef(target_id);
        }

        if method_lower == "nudge" {
            let offset_beats = if let Some(first) = args.first() {
                self.eval_timing_expr_to_beats(first, env)
            } else {
                0.0
            };
            theory_melody::nudge_scheduled_events(&target_id, offset_beats, &mut self.events);
            return RuntimeValue::NodeRef(target_id);
        }

        // FX-fragment preset (SPEC §0.7 & §17): a `preset name(params) = .hpf(...).lpf(...)` defined
        // in a `.tona` file or in the standard library is invoked like a builtin tone-shaper
        // (`lead.telephone()`, `lead.vintage_phaser(rate: 0.8)`).
        if let Some(RuntimeValue::FxPreset { steps, .. }) = env
            .get(&format!("__fx_preset__{method}"))
            .or_else(|| env.get(method))
        {
            let steps = steps.clone();
            let mut preset_env = env.clone();
            let has_param_header = steps
                .first()
                .is_some_and(|s| s.method == "__preset_params__");
            if has_param_header && let Some(header) = steps.first() {
                self.bind_fx_preset_formal_params(header, args, named_args, env, &mut preset_env);
            }
            let body_steps = if has_param_header {
                &steps[1..]
            } else {
                &steps[..]
            };
            let mut current_id = target_id.clone();
            for step in body_steps {
                let target_expr = Expression::Identifier {
                    name: current_id.clone().into(),
                    loc: self.current_call_loc.clone(),
                };
                let named_opt = if step.named_args.is_empty() {
                    None
                } else {
                    Some(&step.named_args)
                };
                if let RuntimeValue::NodeRef(next_id) = self.eval_method_call(
                    &target_expr,
                    &step.method,
                    &step.args,
                    named_opt,
                    &mut preset_env,
                ) {
                    current_id = next_id;
                }
            }
            return RuntimeValue::NodeRef(current_id);
        }

        if method_lower == "bypass" || method_lower == "unbypass" {
            let bypass_val = if method_lower == "unbypass" {
                false
            } else if let Some(first) = args.first() {
                match self.eval_expression(first, env) {
                    RuntimeValue::Bool(b) => b,
                    RuntimeValue::Number(n) => n >= 0.5,
                    RuntimeValue::Str(s) => !matches!(
                        s.trim()
                            .trim_start_matches('#')
                            .to_ascii_lowercase()
                            .as_str(),
                        "false" | "off" | "0"
                    ),
                    _ => true,
                }
            } else {
                true
            };
            if let Some(node) = self.nodes.get_mut(&target_id) {
                node.params.insert(
                    crate::types::constants::PARAM_BYPASS.to_string(),
                    serde_json::json!(bypass_val),
                );
            }
            return RuntimeValue::NodeRef(target_id);
        }

        if method_lower == "stem" {
            let slot = self.resolve_stem_slot_arg(args.first(), env);
            return RuntimeValue::ParamTarget {
                node_id: target_id,
                param_name: slot.port_name().to_string(),
            };
        }

        if method_lower == "channel" || method_lower == "ch" {
            let ch_idx = if let Some(first) = args.first() {
                self.eval_expression(first, env).as_f64().round().max(0.0) as usize
            } else {
                1
            };
            return RuntimeValue::ParamTarget {
                node_id: target_id,
                param_name: format!("channel_{ch_idx}"),
            };
        }

        if method_lower == "aux" || method_lower == "out" {
            let port_idx = if let Some(first) = args.first() {
                self.eval_expression(first, env).as_f64() as usize
            } else {
                1
            };
            let port_name = if method_lower == "aux" {
                format!("aux_out_{port_idx}")
            } else {
                format!("out_{port_idx}")
            };
            return RuntimeValue::ParamTarget {
                node_id: target_id,
                param_name: port_name,
            };
        }

        let explicit_velocity = named_args
            .and_then(|n| {
                n.get(PARAM_VOL)
                    .or_else(|| n.get(PARAM_VOLUME))
                    .or_else(|| n.get(PARAM_GAIN))
                    .or_else(|| n.get("vel"))
            })
            .and_then(|vol_expr| match self.eval_expression(vol_expr, env) {
                RuntimeValue::Number(v) => Some(v),
                _ => None,
            });
        let velocity = explicit_velocity.unwrap_or(DEFAULT_VELOCITY);

        // 1. Automation & DSP FX Chains (e.g. .ladder(), .tape(), .reverb())
        let receiver = automation::AutomationReceiver {
            binding: object,
            target_id: &target_id,
            value: &obj,
        };
        let route_to_chord_perf = sequencing::chord_performance::is_chord_comp_method_call(
            &method_lower,
            args,
            named_args,
        ) || (sequencing::chord_performance::is_chord_slop_method_call(
            &method_lower,
            args,
            named_args,
        ) && !self.is_chordifier_node(&target_id));
        if !route_to_chord_perf
            && let Some(res) =
                self.eval_automation_methods(&receiver, &method_lower, args, named_args, env)
        {
            if let RuntimeValue::NodeRef(ref stage_id) = res
                && let Some(node) = self.nodes.get_mut(stage_id)
            {
                if crate::audio_engine_bridge::resolve_canonical_module(&node.module_type)
                    .eq_ignore_ascii_case("Convolution")
                    && let Some(ir_str) = node
                        .params
                        .get("ir")
                        .or_else(|| node.params.get("ir_path"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                {
                    node.params.insert(
                        crate::types::constants::PARAM_PLUGIN_PATH.to_string(),
                        serde_json::Value::String(ir_str),
                    );
                }
                if let Some((target_mod, fid)) =
                    crate::audio_engine_bridge::resolve_node_filter_topology(
                        &node.module_type,
                        &node.params,
                        Some(stage_id),
                    )
                {
                    node.module_type = target_mod.to_string();
                    node.params
                        .insert("filter_type".to_string(), serde_json::Value::from(fid));
                    node.params.remove("type");
                    node.params.remove("mode");
                }
            }
            return res;
        }

        // 2. Performance FX & Fills (punch-ins, dj_filter, turnarounds)
        if let Some(res) = self.eval_performance_methods(
            &method_lower,
            &target_id,
            velocity,
            args,
            named_args,
            env,
        ) {
            return res;
        }

        // 3. Sequencing, Melody, Chords & Steps
        let prev_drum_voice = self.current_drum_voice_midi;
        if let RuntimeValue::ParamTarget { ref param_name, .. } = obj
            && let Some(voice_note) = crate::theory::drum_voice_note(param_name)
        {
            self.current_drum_voice_midi = Some(f64::from(voice_note));
        }
        let prev_velocity_explicit = core::mem::replace(
            &mut self.call_velocity_explicit,
            explicit_velocity.is_some(),
        );
        let seq_res = self.eval_sequencing_methods(
            &method_lower,
            &target_id,
            velocity,
            args,
            named_args,
            env,
        );
        self.call_velocity_explicit = prev_velocity_explicit;
        self.current_drum_voice_midi = prev_drum_voice;
        if let Some(res) = seq_res {
            return res;
        }

        // 3b. Sampler chop configuration (`.slice(n)` / `.chop(n)` / `.slice_to_drum_rack(n)`).
        if let Some(res) =
            self.eval_sampler_methods(&method_lower, &target_id, args, named_args, env)
        {
            return res;
        }

        // 4. Concise Shorthands: riff, stab
        if method_lower == METHOD_RIFF {
            let mut new_args = args.to_vec();
            if new_args.is_empty() {
                new_args.push(Expression::ArrayLiteral {
                    elements: vec![],
                    loc: crate::types::SourceLocation::default(),
                });
            }
            let target_expr = Expression::Identifier {
                name: target_id.clone().into(),
                loc: self.current_call_loc.clone(),
            };
            return self.eval_method_call(&target_expr, METHOD_MELODY, &new_args, named_args, env);
        }

        if method_lower == METHOD_STAB {
            let target_expr = Expression::Identifier {
                name: target_id.clone().into(),
                loc: self.current_call_loc.clone(),
            };
            return self.eval_method_call(&target_expr, METHOD_CHORDS, args, named_args, env);
        }

        let is_canonical_doc = METHOD_DOCUMENTATION
            .iter()
            .any(|(m_name, _)| m_name.eq_ignore_ascii_case(&method_lower));

        let is_known_alias = crate::audio_engine_bridge::is_known_audio_module(&method_lower)
            || NODE_METHOD_ALIASES
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(&method_lower));

        if !is_canonical_doc && !is_known_alias {
            let suggestion = find_closest_method_suggestion(&method_lower);
            let line = if call_loc.line > 0 { call_loc.line } else { 1 };
            let col = if call_loc.column > 0 {
                call_loc.column
            } else {
                1
            };
            let msg = format!(
                "unknown method '.{method}()' on '{target_id}'; did you mean '{suggestion}'? Unrecognized method '{method}' called on node '{target_id}'."
            );
            let mut diag = crate::types::Diagnostic::new(msg, line, col, SEVERITY_ERROR);
            diag.suggestion = Some(suggestion.clone().into());
            diag.help = Some(format!("did you mean '{suggestion}'?").into());
            self.diagnostics.push(diag);
        }

        RuntimeValue::NodeRef(target_id)
    }

    pub(crate) fn levenshtein_dist(a: &str, b: &str) -> usize {
        let a_chars: Vec<char> = a.chars().collect();
        let b_chars: Vec<char> = b.chars().collect();
        let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
        let mut curr: Vec<usize> = vec![0; b_chars.len() + 1];
        for (i, &ca) in a_chars.iter().enumerate() {
            curr[0] = i + 1;
            for (j, &cb) in b_chars.iter().enumerate() {
                let cost = usize::from(ca != cb);
                curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
            }
            prev.clone_from(&curr);
        }
        prev[b_chars.len()]
    }

    /// Resolves the `.stem(...)` argument (number, role alias, or port name) to a canonical
    /// [`VideoStemSlot`](crate::visual_vocabulary::VideoStemSlot). A missing argument selects the
    /// kick slot (SPEC: `.stem()` defaults to stem 1); an unrecognized argument is an error.
    fn resolve_stem_slot_arg(
        &mut self,
        arg: Option<&Expression>,
        env: &mut Environment,
    ) -> crate::visual_vocabulary::VideoStemSlot {
        use crate::visual_vocabulary::VideoStemSlot;
        const DEFAULT_STEM_SLOT: VideoStemSlot = VideoStemSlot::Kick;
        let Some(arg) = arg else {
            return DEFAULT_STEM_SLOT;
        };
        let value = self.eval_expression(arg, env);
        let resolved = match &value {
            RuntimeValue::Number(n) if n.fract() == 0.0 && *n >= 1.0 => {
                VideoStemSlot::from_number(*n as usize)
            }
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => VideoStemSlot::from_name(s),
            _ => None,
        };
        resolved.unwrap_or_else(|| {
            self.diagnostics.push(crate::types::Diagnostic::new(
                format!(
                    "Unknown VideoOut stem {value:?} in `.stem(...)` (expected 1..=8 or kick, snare, hat, bass, lead, pad, vocal, fx)"
                ),
                self.current_call_loc.line,
                self.current_call_loc.column,
                crate::types::constants::SEVERITY_ERROR,
            ));
            DEFAULT_STEM_SLOT
        })
    }
}

/// Non-module node method aliases and parameter shortcuts not listed in `METHOD_DOCUMENTATION`.
const NODE_METHOD_ALIASES: &[&str] = &[
    "play",
    "play_chord",
    "steps",
    "pattern",
    "four_on_floor",
    "four_on_the_floor",
    "4",
    "on",
    "hits",
    "hit",
    "snare_roll",
    "build",
    CALLEE_AUTOMATE,
    "sidechain",
    "chord",
    "note",
    "trigger",
    "sixteenths",
    "16",
    "eighths",
    "8",
    "notes",
    "line",
    "offbeat",
    "syncopate",
    "shuffle",
    "acid",
    "micro_loop",
    "tail_hold",
    "prenote",
    "3t",
    "harmonize",
    "humanize",
    "envelope",
    "gritty_12bit",
    "jazz_warmth",
    "mellow",
    "tine_piano",
    "reed_piano",
    "mix",
    "drv",
    "vol",
    "volume",
    "room",
    "damp",
    "feedback",
    "fb",
    "frequency",
    "freq",
    "width",
    "wid",
    "pitch",
    "cutoff",
    "res",
    "resonance",
];

/// Pattern-transform and utility method names included in typo suggestions alongside
/// `METHOD_DOCUMENTATION`, `NODE_METHOD_ALIASES`, and `ModuleRegistry`.
const PATTERN_TRANSFORM_METHODS: &[&str] = &[
    "reverse",
    "rev",
    "invert",
    "inv",
    "transpose",
    "shift",
    "rotate",
    "slice",
    "take",
    "drop",
    "retrograde_invert",
    "ri",
    "chop",
    "stretch",
    "quantize",
    "intervals",
    "palindrome",
    "linger",
    "jux",
    "ratchet",
    "sometimes",
    "often",
    "rarely",
    "degrade_by",
    "degrade",
    "interleave",
    "mask",
    "alternate",
    "clamp",
    "drop_rests",
    "every",
    "nudge",
    "vel",
    "velocity",
    "gain_vel",
    "crescendo",
    "swell",
    "decrescendo",
    "fade_vel",
    "dynamics",
    "accent",
    "param",
    "with",
    "clone",
    "derive",
    "bypass",
    "unbypass",
];

pub(crate) fn find_closest_method_suggestion(method: &str) -> String {
    let needle = method.to_ascii_lowercase();
    let registry = crate::audio_engine_bridge::module_registry();
    METHOD_DOCUMENTATION
        .iter()
        .map(|&(name, _)| name.to_string())
        .chain(NODE_METHOD_ALIASES.iter().map(|&name| name.to_string()))
        .chain(
            PATTERN_TRANSFORM_METHODS
                .iter()
                .map(|&name| name.to_string()),
        )
        .chain(registry.get_registered_modules().iter().flat_map(|desc| {
            core::iter::once(desc.snake_case_name()).chain(desc.effective_aliases())
        }))
        .filter(|cand| !cand.eq_ignore_ascii_case(&needle))
        .min_by_key(|cand| {
            let cand_lower = cand.to_ascii_lowercase();
            let is_prefix = needle.len() >= 3 && cand_lower.starts_with(&needle);
            (
                !is_prefix,
                Evaluator::levenshtein_dist(&needle, &cand_lower),
                cand.len(),
            )
        })
        .unwrap_or_else(|| METHOD_DOCUMENTATION[0].0.to_string())
}
