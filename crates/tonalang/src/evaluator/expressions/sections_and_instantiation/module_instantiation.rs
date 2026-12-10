//! Fallback module, external plugin, and `Bus` / `Layer` constructor evaluation.

use super::{
    super::{MODULE_AMPLIFIER, MODULE_DRUM_MACHINE, PARAM_SAMPLE, PARAM_TYPE, PARAM_WAVEFORM},
    Environment, Evaluator, Expression, HashMap, NODE_OUT, RuntimeValue, String, ToString, Vec,
};
use crate::evaluator::routing_graph;

impl Evaluator {
    pub(crate) fn eval_builtin_fallback(
        &mut self,
        callee: &str,
        callee_lower: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let first_arg_str = args
            .first()
            .filter(|arg| {
                !matches!(
                    arg,
                    Expression::FunctionCall { callee: fc, .. }
                        if matches!(
                            fc.to_ascii_lowercase().as_str(),
                            "resample" | "async_resample" | "voice" | "tts" | "ferris_voice" | "vocal"
                        ) || crate::audio_engine_bridge::is_known_audio_module(fc)
                )
            })
            .map(|arg| self.eval_expression(arg, env).as_str());
        if let Some((plugin_mod, plugin_path)) =
            routing_graph::resolve_external_plugin_constructor("", callee, first_arg_str.as_deref())
        {
            let prefix = callee_lower.replace(|c: char| !c.is_alphanumeric(), "_");
            let node_id = alloc::format!("{prefix}_{}", self.inline_counter);
            self.inline_counter += 1;
            let mut params = HashMap::new();
            if !plugin_path.is_empty() {
                params.insert(
                    crate::types::constants::PARAM_PLUGIN_PATH.to_string(),
                    serde_json::json!(plugin_path),
                );
                if let Some(diag) = routing_graph::check_plugin_binary_warning(
                    &plugin_path,
                    self.current_call_loc.line,
                    self.current_call_loc.column,
                ) {
                    routing_graph::stamp_active_missing_policy(&mut params);
                    if let crate::capabilities::frozen_tracks::MissingErrorDisposition::EmitNow(
                        immediate,
                    ) = crate::capabilities::frozen_tracks::hold_missing_error(
                        diag,
                        crate::capabilities::frozen_tracks::MissingCapabilityKind::PluginInstrument,
                    ) {
                        self.diagnostics.push(immediate);
                    }
                }
            }
            if let Some(n_args) = named_args {
                let mut sorted_n_args: Vec<(&String, &Expression)> = n_args.iter().collect();
                sorted_n_args.sort_by_key(|(k, _)| k.as_str());
                for (k, v) in sorted_n_args {
                    let val = self.eval_expression(v, env);
                    params.insert(k.clone(), val.to_json_val());
                }
            }
            self.nodes.insert(
                node_id.clone(),
                crate::types::AudioNodeConfig {
                    id: node_id.clone(),
                    module_type: plugin_mod.to_string(),
                    params,
                },
            );
            crate::capabilities::frozen_tracks::attach_held_error_to_node(&node_id);
            self.connections
                .push(crate::types::AudioConnection::audio(&node_id, NODE_OUT));
            return RuntimeValue::NodeRef(node_id);
        }
        if callee
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase())
            && args.is_empty()
            && named_args.is_some()
        {
            let prefix = callee_lower.replace(|c: char| !c.is_alphanumeric(), "_");
            let node_id = alloc::format!("{prefix}_{}", self.inline_counter);
            self.inline_counter += 1;
            if self.try_clone_track_with_overrides(&node_id, callee, named_args, env) {
                return env
                    .get(&node_id)
                    .cloned()
                    .unwrap_or_else(|| RuntimeValue::NodeRef(node_id));
            }
        }
        let is_archetype =
            crate::evaluator::declarations_and_pipes::is_polysynth_archetype_callee(callee_lower);
        if is_archetype || crate::audio_engine_bridge::is_known_audio_module(callee) {
            let is_bus_ctor =
                !is_archetype && crate::audio_engine_bridge::is_bus_constructor(callee);
            let mut canonical = if is_archetype {
                crate::types::constants::MODULE_POLY_SYNTH.to_string()
            } else if is_bus_ctor {
                MODULE_AMPLIFIER.to_string()
            } else {
                crate::audio_engine_bridge::resolve_canonical_module(callee)
            };
            let prefix = callee_lower.replace(|c: char| !c.is_alphanumeric(), "_");
            let ctor_idx = self.inline_counter;
            let mut node_id = alloc::format!("{prefix}_{ctor_idx}");
            self.inline_counter += 1;
            let ctor_conn_start = self.connections.len();
            let mut params = HashMap::new();
            let mut video_shader_expr: Option<&Expression> = None;
            let mut video_sdf_expr: Option<&Expression> = None;
            if let Some(waveform) = crate::audio_engine_bridge::waveform_for_callee(callee) {
                params.insert(PARAM_WAVEFORM.to_string(), serde_json::json!(waveform));
            }
            if canonical == audio_engine::modules::names::MODULE_LOOPER {
                params.insert("slice_count".to_string(), serde_json::json!(16));
            }
            if crate::evaluator::declarations_and_pipes::apply_polysynth_archetype_defaults(
                callee_lower,
                &mut params,
            ) && let Some(first_arg) = args.first()
            {
                let v = self.eval_expression(first_arg, env);
                params.insert(PARAM_WAVEFORM.to_string(), v.to_json_val());
            }
            if let Some(n_args) = named_args {
                let mut sorted_n_args: Vec<(&String, &Expression)> = n_args.iter().collect();
                sorted_n_args.sort_by_key(|(k, _)| k.as_str());
                for (k, v) in sorted_n_args {
                    if canonical == audio_engine::modules::names::MODULE_VIDEO_OUT {
                        if matches!(k.as_str(), "shader" | "pixel_shader" | "shader_wgsl") {
                            video_shader_expr = Some(v);
                            continue;
                        }
                        if matches!(k.as_str(), "sdf" | "sdf_shader") {
                            video_sdf_expr = Some(v);
                            continue;
                        }
                    }
                    let k = crate::evaluator::positional_args::resolve_reverb_time_decay_key(
                        &canonical, k, v,
                    );
                    let conn_start = self.connections.len();
                    let raw_val = self
                        .eval_node_param_with_inline_modulation(&canonical, &node_id, k, v, env);
                    if canonical == crate::types::constants::MODULE_POLY_SYNTH
                        && matches!(k.to_ascii_lowercase().as_str(), "drive" | "drv")
                        && self.connections.len() > conn_start
                    {
                        let srcs: Vec<serde_json::Value> = self.connections[conn_start..]
                            .iter()
                            .filter(|c| c.is_modulation)
                            .map(|c| serde_json::Value::String(c.source_id.clone()))
                            .collect();
                        if !srcs.is_empty() {
                            params.insert(
                                crate::evaluator::statements::preset_overrides::PARAM_DRIVE_MOD_SOURCES
                                    .to_string(),
                                serde_json::Value::Array(srcs),
                            );
                        }
                    }
                    let val = crate::evaluator::positional_args::apply_drum_pitch_unit_hint(
                        &canonical,
                        k,
                        v,
                        raw_val,
                        &mut params,
                    );
                    routing_graph::insert_normalized_node_param(
                        &canonical,
                        k,
                        val,
                        matches!(v, Expression::NoteLiteral { .. }),
                        &mut params,
                    );
                }
            }
            // Store first positional arg of DrumMachine as drum type (e.g. Drum(#hat_closed)).
            if canonical == MODULE_DRUM_MACHINE
                && let Some(first_arg) = args.first()
            {
                let drum_type = self.eval_expression(first_arg, env).as_str();
                let resolved = env.resolve_symbol(&drum_type);
                let clean = resolved
                    .trim_start_matches('#')
                    .trim_start_matches(':')
                    .to_string();
                if !clean.is_empty() {
                    params.insert(PARAM_TYPE.to_string(), serde_json::json!(clean));
                }
            } else if canonical == audio_engine::modules::names::MODULE_VIDEO_OUT
                && let Some(first_arg) = args.first()
            {
                if Self::is_visual_shader_arg(first_arg, env) {
                    video_shader_expr = Some(first_arg);
                } else {
                    let preset_str = self.eval_expression(first_arg, env).as_str();
                    if !preset_str.is_empty() {
                        params.insert("palette".to_string(), serde_json::json!(preset_str));
                    }
                }
            }
            if canonical == crate::types::constants::MODULE_MIXER || is_bus_ctor {
                let mut bus_members = alloc::vec::Vec::new();
                for arg in args {
                    let val = self.eval_expression(arg, env);
                    let member_id = match val {
                        RuntimeValue::NodeRef(id) => Some(id),
                        RuntimeValue::Str(s) if !s.trim().is_empty() => {
                            let inject_role_gain = !self.automix_off;
                            Some(routing_graph::ensure_node_provisioned(
                                &s,
                                &mut self.nodes,
                                &mut self.connections,
                                inject_role_gain,
                            ))
                        }
                        _ => None,
                    };
                    if let Some(src_id) = member_id {
                        if !self.nodes.contains_key(&src_id) {
                            let inject_role_gain = !self.automix_off;
                            routing_graph::ensure_node_provisioned(
                                &src_id,
                                &mut self.nodes,
                                &mut self.connections,
                                inject_role_gain,
                            );
                        }
                        let root_gen = routing_graph::find_root_generator(
                            &src_id,
                            &self.nodes,
                            &self.connections,
                        );
                        let chain_tail =
                            routing_graph::find_chain_tail(&src_id, &self.nodes, &self.connections);
                        self.connections.retain(|c| {
                            !((c.source_id == chain_tail
                                || c.source_id == src_id
                                || c.source_id == root_gen)
                                && crate::types::constants::is_terminal_node(&c.target_id)
                                && !c.is_modulation
                                && c.target_param.is_none())
                        });
                        self.connections
                            .push(crate::types::AudioConnection::audio(&chain_tail, &node_id));
                        self.explicitly_routed_sources.insert(chain_tail);
                        self.explicitly_routed_sources.insert(src_id);
                        self.explicitly_routed_sources.insert(root_gen.clone());
                        if !bus_members.contains(&root_gen) {
                            bus_members.push(root_gen);
                        }
                    }
                }
                // Always record `bus_members` so `find_root_generator` and return-bus handling identify this Bus.
                params.insert("bus_members".to_string(), serde_json::json!(bus_members));
            } else if !crate::evaluator::declarations_and_pipes::is_polysynth_archetype_callee(
                callee_lower,
            ) {
                let mut selects_variant = crate::audio_engine_bridge::module_registry()
                    .get_leading_argument(&canonical)
                    != audio_engine::graph::LeadingArgument::None;
                let mut first_was_mode_tag = false;
                if canonical == "PitchLock"
                    && let Some(first_arg) = args.first()
                {
                    let first_val = self.eval_expression(first_arg, env);
                    if matches!(first_val, RuntimeValue::Str(_))
                        && let Some(mode_num) = routing_graph::resolve_symbolic_enum_param(
                            "PitchLock",
                            "mode",
                            &first_val,
                        )
                    {
                        params.insert("mode".to_string(), serde_json::json!(mode_num));
                        selects_variant = true;
                        first_was_mode_tag = true;
                    }
                } else if canonical == audio_engine::modules::names::MODULE_NEURAL_AMP
                    && let Some(first_arg) = args.first()
                {
                    let first_val = self.eval_expression(first_arg, env);
                    if let RuntimeValue::Str(model_ref) = first_val
                        && !model_ref.trim().is_empty()
                    {
                        params
                            .entry(audio_engine::modules::neural_amp::PARAM_MODEL_PATH.to_string())
                            .or_insert_with(|| serde_json::Value::String(model_ref));
                        selects_variant = true;
                    }
                } else if matches!(canonical.as_str(), "Granular" | "Wavetable" | "AudioClip")
                    && let Some(first_arg) = args.first()
                {
                    const RESAMPLE_NODE_PREFIX: &str = "resample_";
                    let first_val = self.eval_expression(first_arg, env);
                    if let RuntimeValue::NodeRef(ref src_id) = first_val {
                        if let Some(sample_val) = self
                            .nodes
                            .get(src_id)
                            .and_then(|src_cfg| src_cfg.params.get(PARAM_SAMPLE))
                            .cloned()
                        {
                            params.entry(PARAM_SAMPLE.to_string()).or_insert(sample_val);
                        } else {
                            params.insert(
                                PARAM_SAMPLE.to_string(),
                                serde_json::Value::String(src_id.clone()),
                            );
                        }
                        if src_id.starts_with(RESAMPLE_NODE_PREFIX) {
                            self.nodes.remove(src_id);
                            self.connections
                                .retain(|c| c.source_id != *src_id && c.target_id != *src_id);
                        }
                        selects_variant = true;
                    } else if let RuntimeValue::Str(ref sample_path) = first_val
                        && !sample_path.trim().is_empty()
                    {
                        params
                            .entry(PARAM_SAMPLE.to_string())
                            .or_insert_with(|| serde_json::Value::String(sample_path.clone()));
                        selects_variant = true;
                    }
                }
                let call = crate::evaluator::positional_args::PositionalCall {
                    canonical: &canonical,
                    callee,
                    args,
                    leading_variant_args: usize::from(selects_variant),
                };
                self.bind_positional_args_for_node(&call, Some(&node_id), &mut params, env);
                if canonical == "PitchLock" {
                    self.apply_default_pitch_lock_key_and_scale(&mut params, first_was_mode_tag);
                }
            }
            self.finalize_anonymous_constructor_filter_topology(
                &mut node_id,
                (callee, ctor_idx, ctor_conn_start),
                &mut canonical,
                &mut params,
            );
            if video_shader_expr.is_some() || video_sdf_expr.is_some() {
                let loc = self.current_call_loc.clone();
                self.compile_and_attach_video_shader(
                    &mut params,
                    video_shader_expr,
                    video_sdf_expr,
                    env,
                    &loc,
                );
            }
            let stored_module_type = if callee
                .trim()
                .eq_ignore_ascii_case(crate::types::constants::MODULE_DRUM_RACK)
            {
                String::from(crate::types::constants::MODULE_DRUM_RACK)
            } else {
                canonical.clone()
            };
            if let Some(diag) = routing_graph::check_external_io_host_warning(
                &stored_module_type,
                self.current_call_loc.line,
                self.current_call_loc.column,
            ) {
                self.diagnostics.push(diag);
            }
            self.nodes.insert(
                node_id.clone(),
                crate::types::AudioNodeConfig {
                    id: node_id.clone(),
                    module_type: stored_module_type,
                    params,
                },
            );
            // Auto-wire audio generators/effects/mixers/loopers to `out` (excluding control/utility modules).
            if !crate::audio_engine_bridge::is_control_or_utility_module(&canonical)
                || canonical == crate::types::constants::MODULE_MIXER
                || canonical == audio_engine::modules::names::MODULE_LOOPER
                || canonical == audio_engine::modules::names::MODULE_LIVE_LOOPER
            {
                self.connections
                    .push(crate::types::AudioConnection::audio(&node_id, NODE_OUT));
            }
            return RuntimeValue::NodeRef(node_id);
        }
        RuntimeValue::NodeRef(callee.to_string())
    }
}
