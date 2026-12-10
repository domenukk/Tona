//! Dynamic `ModuleRegistry` and external plugin (`Vst3`, `Clap`, `AudioUnit`, `Plugin`) inline FX chains.

use hashbrown::HashMap;

use super::{
    AudioNodeConfig, Environment, Evaluator, Expression, KW_FILTER, METHOD_DJ, METHOD_DJ_FILTER,
    METHOD_HPF, METHOD_LPF, PARAM_FROM, PARAM_TO, RuntimeValue, ToString,
};

impl Evaluator {
    fn resolve_inline_plugin_stage_method(
        &mut self,
        method_lower: &str,
        target_id: &str,
        args: &[Expression],
        env: &mut Environment,
    ) -> Option<(alloc::string::String, alloc::string::String)> {
        let is_explicit_plugin_alias =
            super::super::chain_stages::is_external_plugin_stage_alias(method_lower);
        let root_id = crate::evaluator::routing_graph::find_root_generator(
            target_id,
            &self.nodes,
            &self.connections,
        );
        let is_clap_path_stage =
            method_lower == "clap" && !self.is_drum_machine_node(&root_id) && !args.is_empty();
        if !is_explicit_plugin_alias && !is_clap_path_stage {
            return None;
        }
        let first_val = args.first().map(|e| self.eval_expression(e, env));
        let first_str = first_val.as_ref().and_then(|v| match v {
            RuntimeValue::Str(s) => Some(s.as_str()),
            _ => None,
        });
        let probe_callee = if is_clap_path_stage {
            "Clap"
        } else {
            method_lower
        };
        let probe_kind = if is_explicit_plugin_alias {
            "plugin"
        } else {
            ""
        };
        crate::evaluator::routing_graph::resolve_external_plugin_constructor(
            probe_kind,
            probe_callee,
            first_str,
        )
        .map(|(m, p)| (m.to_string(), p))
    }

    pub(crate) fn eval_auto_dsp_chain(
        &mut self,
        method_lower: &str,
        target_id: &str,
        _obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let is_sweep_param = named_args.is_some_and(|n| {
            n.contains_key(PARAM_FROM) || n.contains_key(PARAM_TO) || n.contains_key("sweep")
        });
        if is_sweep_param
            && matches!(
                method_lower,
                METHOD_DJ_FILTER | METHOD_DJ | "punch" | KW_FILTER | METHOD_HPF | METHOD_LPF
            )
        {
            return None;
        }
        if method_lower == "clip"
            && named_args.is_some_and(|n| {
                n.contains_key("id")
                    || n.contains_key("start")
                    || n.contains_key("at")
                    || n.contains_key("dur")
                    || n.contains_key("start_bar")
            })
        {
            return None;
        }
        if matches!(
            method_lower,
            "arp"
                | "arpeggiate"
                | "euclid"
                | "euclidean"
                | "roll"
                | "snare_roll"
                | "build"
                | "four"
                | "offbeat"
                | "drone"
                | "walk"
                | "on"
                | "hits"
                | "hit"
                | "note"
                | "trigger"
                | "every"
                | "chords"
                | "progression"
                | "melody"
                | "notes"
                | "degrees"
                | "play"
                | "step"
                | "steps"
                | "pattern"
                | "bend"
                | "grace"
                | "triplets"
                | "trill"
        ) {
            return None;
        }

        let inline_plugin =
            self.resolve_inline_plugin_stage_method(method_lower, target_id, args, env);
        let mod_type_opt = if let Some((ref plugin_mod, _)) = inline_plugin {
            Some(plugin_mod.clone())
        } else {
            let canonical_candidate =
                crate::audio_engine_bridge::resolve_canonical_module(method_lower);
            if crate::audio_engine_bridge::module_registry().is_generator(&canonical_candidate) {
                return None;
            }
            crate::audio_engine_bridge::is_known_audio_module(&canonical_candidate)
                .then_some(canonical_candidate)
        };

        let mut canonical_mod = mod_type_opt?;
        let fx_id = alloc::format!("{}_{}_{}", target_id, method_lower, self.inline_counter);
        self.inline_counter += 1;

        let mut params = HashMap::new();
        let mut leading_variant_args = 0;
        if let Some((_, ref plugin_path)) = inline_plugin {
            if !args.is_empty() {
                leading_variant_args = 1;
            }
            if !plugin_path.is_empty() {
                params.insert(
                    crate::types::constants::PARAM_PLUGIN_PATH.to_string(),
                    serde_json::json!(plugin_path),
                );
                if let Some(diag) = crate::evaluator::routing_graph::check_plugin_binary_warning(
                    plugin_path,
                    self.current_call_loc.line,
                    self.current_call_loc.column,
                ) {
                    crate::evaluator::routing_graph::stamp_active_missing_policy(&mut params);
                    self.diagnostics
                        .push(crate::capabilities::frozen_tracks::settle_inline_effect_error(diag));
                }
            }
        }

        if let Some(diag) = crate::evaluator::routing_graph::check_external_io_host_warning(
            &canonical_mod,
            self.current_call_loc.line,
            self.current_call_loc.column,
        ) {
            self.diagnostics.push(diag);
        }

        let mut secondary_audio_inputs: alloc::vec::Vec<(
            alloc::string::String,
            alloc::string::String,
        )> = alloc::vec::Vec::new();
        if let Some(named) = named_args {
            for (k, v) in named {
                let eff_k = crate::evaluator::positional_args::resolve_reverb_time_decay_key(
                    &canonical_mod,
                    k,
                    v,
                );
                let val = self.eval_node_param_with_inline_modulation(
                    &canonical_mod,
                    &fx_id,
                    eff_k,
                    v,
                    env,
                );
                if matches!(k.as_str(), "carrier" | "sidechain" | "sc" | "modulator")
                    && let RuntimeValue::NodeRef(ref src_id) = val
                {
                    let port_name = if k == "sc" { "sidechain" } else { k.as_str() };
                    secondary_audio_inputs.push((port_name.to_string(), src_id.clone()));
                    continue;
                }
                crate::evaluator::routing_graph::insert_normalized_node_param(
                    &canonical_mod,
                    eff_k,
                    val,
                    matches!(v, Expression::NoteLiteral { .. }),
                    &mut params,
                );
            }
        }

        let mut first_was_mode_tag = false;
        if inline_plugin.is_none() {
            if canonical_mod == "PitchLock"
                && let Some(first_arg) = args.first()
            {
                let first_val = self.eval_expression(first_arg, env);
                if matches!(first_val, RuntimeValue::Str(_))
                    && let Some(mode_num) =
                        crate::evaluator::routing_graph::resolve_symbolic_enum_param(
                            "PitchLock",
                            "mode",
                            &first_val,
                        )
                {
                    params.insert("mode".to_string(), serde_json::Value::from(mode_num));
                    leading_variant_args = 1;
                    first_was_mode_tag = true;
                }
            } else if canonical_mod == audio_engine::modules::names::MODULE_NEURAL_AMP
                && let Some(first_arg) = args.first()
            {
                let first_val = self.eval_expression(first_arg, env);
                if let RuntimeValue::Str(model_ref) = first_val
                    && !model_ref.trim().is_empty()
                {
                    params
                        .entry(audio_engine::modules::neural_amp::PARAM_MODEL_PATH.to_string())
                        .or_insert_with(|| serde_json::Value::String(model_ref));
                    leading_variant_args = 1;
                }
            } else if canonical_mod == "Vocoder"
                && let Some(first_arg) = args.first()
                && !secondary_audio_inputs.iter().any(|(p, _)| p == "carrier")
            {
                let first_val = self.eval_expression(first_arg, env);
                if let RuntimeValue::NodeRef(src_id) = first_val {
                    secondary_audio_inputs.push(("carrier".to_string(), src_id));
                    leading_variant_args = 1;
                }
            }
        }

        let call = crate::evaluator::positional_args::PositionalCall {
            canonical: &canonical_mod,
            callee: method_lower,
            args,
            leading_variant_args,
        };
        self.bind_positional_args_for_node(&call, Some(&fx_id), &mut params, env);
        Self::finalize_inline_filter_stage(method_lower, &mut canonical_mod, &mut params);
        if canonical_mod == "PitchLock" {
            self.apply_default_pitch_lock_key_and_scale(&mut params, first_was_mode_tag);
            let root_gen = crate::evaluator::routing_graph::find_root_generator(
                target_id,
                &self.nodes,
                &self.connections,
            );
            if let Some(base_midi) = self
                .nodes
                .get(&root_gen)
                .and_then(|n| n.params.get("voice_base_midi"))
                .and_then(serde_json::Value::as_f64)
            {
                let ref_hz = audio_engine::theory::midi_to_freq(base_midi);
                params
                    .entry("reference_pitch".to_string())
                    .or_insert_with(|| serde_json::json!(ref_hz));
            }
        }

        let is_non_audio_sink =
            crate::evaluator::routing_graph::is_non_audio_sink_module(&canonical_mod);
        self.nodes.insert(
            fx_id.clone(),
            AudioNodeConfig {
                id: fx_id.clone(),
                module_type: canonical_mod,
                params,
            },
        );

        let chain_tail = crate::evaluator::routing_graph::find_chain_tail(
            target_id,
            &self.nodes,
            &self.connections,
        );
        if !is_non_audio_sink {
            self.connections.retain(|c| {
                !(c.source_id == chain_tail
                    && crate::types::constants::is_terminal_node(&c.target_id)
                    && !c.is_modulation
                    && c.target_param.is_none())
            });
        }
        self.connect_audio_nodes(&chain_tail, &fx_id);
        for (port_name, raw_src_id) in secondary_audio_inputs {
            let src_id = if matches!(port_name.as_str(), "carrier" | "modulator") {
                self.promote_inline_resample_aux_input(&fx_id, &port_name, &raw_src_id)
            } else {
                raw_src_id
            };
            let src_root = crate::evaluator::routing_graph::find_root_generator(
                &src_id,
                &self.nodes,
                &self.connections,
            );
            let src_tail = crate::evaluator::routing_graph::find_chain_tail(
                &src_id,
                &self.nodes,
                &self.connections,
            );
            if matches!(port_name.as_str(), "carrier" | "modulator") {
                self.connections.retain(|c| {
                    !((c.source_id == src_tail || c.source_id == src_id || c.source_id == src_root)
                        && crate::types::constants::is_terminal_node(&c.target_id)
                        && !c.is_modulation
                        && c.target_param.is_none())
                });
                self.explicitly_routed_sources.insert(src_tail.clone());
                self.explicitly_routed_sources.insert(src_id);
                self.explicitly_routed_sources.insert(src_root);
            }
            self.connections.push(super::super::AudioConnection {
                source_id: src_tail,
                source_port: None,
                target_id: fx_id.clone(),
                is_modulation: false,
                target_param: Some(port_name),
                mod_amount: None,
                mod_offset: None,
                mod_via: None,
            });
        }
        if !is_non_audio_sink {
            self.connections.push(super::super::AudioConnection::audio(
                &fx_id,
                crate::types::constants::NODE_OUT,
            ));
        }
        Some(RuntimeValue::NodeRef(fx_id))
    }
}
