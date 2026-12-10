//! Instrument declaration binding, config overrides, and audio/modulation pipe routing.

use super::{
    AUTO_FILTER_SUFFIX, AudioConnection, AudioNodeConfig, Declaration, Environment, Evaluator,
    Expression, HashMap, KW_CONST, KW_EFFECT, KW_FILTER, KW_LET, KW_SAMPLE, KW_SYNTH, MODULE_DELAY,
    MODULE_DRUM_MACHINE, MODULE_LADDER_FILTER, MODULE_POLY_SYNTH, MODULE_SAMPLER, NODE_MASTER,
    NODE_OUT, PARAM_CUTOFF, PARAM_DRIVE, PARAM_GAIN, PARAM_LFO, PARAM_LPF, PARAM_MOD, PARAM_RES,
    PARAM_RESONANCE, PARAM_SAMPLE, PARAM_TYPE, RuntimeValue, SEVERITY_ERROR, String, ToString,
    format, resolve_module_env, role_default_gain, role_from_name, routing_graph,
};

mod bind_helpers;
mod video_shader;
pub mod video_timeline;

use crate::types::constants::PARAM_TARGET_ID;

/// True when `callee` is a `PolySynth` archetype preset constructor (`Bass`, `Pluck`, `Lead`, `Pad`).
pub fn is_polysynth_archetype_callee(callee: &str) -> bool {
    matches!(
        callee.trim().to_ascii_lowercase().as_str(),
        "bass"
            | "subbass"
            | "sub"
            | "pluck"
            | "arp"
            | "arpeggio"
            | "lead"
            | "supersaw"
            | "pad"
            | "strings"
            | "atmosphere"
    )
}

pub fn apply_polysynth_archetype_defaults(
    callee_lower: &str,
    params: &mut HashMap<String, serde_json::Value>,
) -> bool {
    let (wf, voices, att, dec, sus, rel, cut) = match callee_lower {
        "bass" | "subbass" | "sub" => ("saw", 2, 0.004, 0.24, 0.75, 0.07, 320.0),
        "pluck" | "arp" | "arpeggio" => ("saw", 8, 0.004, 0.22, 0.15, 0.11, 1800.0),
        "lead" | "supersaw" => ("saw", 8, 0.006, 0.35, 0.70, 0.20, 4800.0),
        "pad" | "strings" | "atmosphere" => ("pad", 8, 0.35, 1.60, 0.80, 1.00, 2200.0),
        _ => return false,
    };
    params.insert("waveform".to_string(), serde_json::json!(wf));
    params.insert("voices".to_string(), serde_json::json!(voices));
    params.insert("attack".to_string(), serde_json::json!(att));
    params.insert("decay".to_string(), serde_json::json!(dec));
    params.insert("sustain".to_string(), serde_json::json!(sus));
    params.insert("release".to_string(), serde_json::json!(rel));
    params.insert("cutoff".to_string(), serde_json::json!(cut));
    true
}

/// Node id a binding name resolves to. Terminal aliases (`master`, `main`, `dac`, ...) fold onto
/// the single output terminal so `master = MasterBus { .. }` overrides the real master instead of
/// creating a phantom terminal node; every other name is its own node id.
fn binding_node_id(name: &str) -> &str {
    if name != NODE_MASTER && crate::types::constants::is_terminal_node(name) {
        NODE_MASTER
    } else {
        name
    }
}

#[must_use]
fn is_explicit_filter_module(canonical: &str) -> bool {
    matches!(
        canonical,
        "LowPass"
            | "HighPass"
            | "BandPass"
            | "Notch"
            | "LadderFilter"
            | "ZdfFilter"
            | "SallenKey"
            | "DjFilter"
            | "AutoFilter"
            | "StateVariableFilter"
            | "BiquadFilter"
            | "CombFilter"
            | "FormantFilter"
    )
}

impl Evaluator {
    /// FU3: rejects a reserved output-terminal keyword used as the name of a generator /
    /// instrument (e.g. `master = PolySynth { .. }`). Folding it onto the `out` terminal would turn
    /// the instrument INTO the output sink and render it silently. Returns `true` when rejected.
    pub(crate) fn reject_generator_named_after_terminal(
        &mut self,
        name: &str,
        module_type: &str,
        loc: &crate::types::SourceLocation,
    ) -> bool {
        if !crate::types::constants::is_terminal_node(name)
            || !routing_graph::is_generator_module(module_type)
        {
            return false;
        }
        self.diagnostics.push(crate::types::Diagnostic::new(
            format!(
                "`{name}` is a reserved output-terminal keyword and cannot be used as an \
                 instrument/generator name (declared as `{module_type}`): it would be merged \
                 into the `out` terminal and render silently. Use a non-reserved name \
                 (e.g. `lead`, `bass`, or `{name}_synth`)."
            ),
            loc.line,
            loc.column,
            SEVERITY_ERROR,
        ));
        true
    }

    /// [`Self::reject_generator_named_after_terminal`] for a bare `name = <expr>` binding whose
    /// initializer already evaluated to `node_id`: checks the chain's root generator module.
    pub(crate) fn reject_terminal_bound_to_generator(
        &mut self,
        name: &str,
        node_id: &str,
        loc: &crate::types::SourceLocation,
    ) -> bool {
        let root_id = routing_graph::find_root_generator(node_id, &self.nodes, &self.connections);
        let Some(module_type) = self
            .nodes
            .get(&root_id)
            .map(|node| node.module_type.clone())
        else {
            return false;
        };
        self.reject_generator_named_after_terminal(name, &module_type, loc)
    }

    /// Re-points every event scheduled against `old_id` at `new_id`. Initializer chains are
    /// evaluated against the anonymous constructor id (`saw_0` in `lead = Saw().lpf(400, 3800)`),
    /// so a sweep scheduled there must follow the node when it is renamed to the binding.
    pub(crate) fn retarget_events(&mut self, old_id: &str, new_id: &str) {
        for event in &mut self.events {
            if event.target_id == old_id {
                event.target_id = new_id.to_string();
            }
            if let Some(param_target) = event.params.get_mut(PARAM_TARGET_ID)
                && param_target.as_str() == Some(old_id)
            {
                *param_target = serde_json::json!(new_id);
            }
        }
    }

    pub(crate) fn eval_declaration(&mut self, decl: Declaration, env: &mut Environment) {
        let Declaration {
            kind: raw_kind,
            name,
            module_type,
            init,
            config,
            loc,
        } = decl;
        let kind = raw_kind.strip_prefix("allow_unused:").unwrap_or(raw_kind);
        // Preset / synth copy-with-overrides (SPEC §0.7): `let keys = Rhodes { cutoff: 4.khz }`.
        // When the declared `module_type` names a preset or synth definition in scope, instantiate
        // it and apply the `{ ... }` overrides to its root node, rather than treating `Rhodes` as an
        // unknown module. Falls through to the normal path when no such definition exists.
        if self.try_eval_preset_declaration(name, module_type, config, env) {
            return;
        }
        // Track copy-with-overrides (SPEC §8): `let kick2 = kick { decay: 80.ms }`.
        // When `module_type` is a lowercase identifier naming an existing track node, clone
        // its generator and FX chain and apply `{ ... }` overrides.
        if let Some(type_name) = module_type
            && type_name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase())
            && self.try_clone_track_with_overrides(name, type_name, config, env)
        {
            return;
        }
        // Preset / synth definitions invoked in call position: `let sub = SubBass()` or
        // `let lead = MyLead(cutoff: 2.khz)`. When the callee names a definition in scope (from
        // the standard library or the user script), instantiate it through the normal user-defined path so a
        // preset SHADOWS the generic archetype inference and registry modules below (SPEC §0.7
        // user-overridable builtins). Falls through when no such definition exists.
        if let Some(Expression::FunctionCall {
            callee,
            args,
            named_args,
            ..
        }) = init
        {
            if let Some((mod_name, func_name)) = callee.split_once('.') {
                if let Some(RuntimeValue::Module(mod_env)) = env.get(mod_name) {
                    let mut mod_env_clone = (**mod_env).clone();
                    if let Some(RuntimeValue::SynthDefinition {
                        params: formal_params,
                        ..
                    }) = mod_env_clone.get(func_name).cloned()
                    {
                        let func_lower = func_name.to_ascii_lowercase();
                        if let Some(RuntimeValue::NodeRef(root)) = self.try_eval_user_defined(
                            func_name,
                            &func_lower,
                            args,
                            named_args.as_ref(),
                            &mut mod_env_clone,
                        ) {
                            self.apply_definition_root_overrides(
                                &root,
                                &formal_params,
                                named_args.as_ref(),
                                env,
                            );
                            self.bind_generator_result(name, &root, env);
                            return;
                        }
                    }
                }
            } else if let Some(RuntimeValue::SynthDefinition {
                params: formal_params,
                ..
            }) = env.get(callee).cloned()
            {
                let callee_lower = callee.to_ascii_lowercase();
                if let Some(RuntimeValue::NodeRef(root)) = self.try_eval_user_defined(
                    callee,
                    &callee_lower,
                    args,
                    named_args.as_ref(),
                    env,
                ) {
                    self.apply_definition_root_overrides(
                        &root,
                        &formal_params,
                        named_args.as_ref(),
                        env,
                    );
                    self.bind_generator_result(name, &root, env);
                    return;
                }
            }
        }
        if let Some(Expression::MethodCall {
            object,
            method,
            args,
            named_args,
            ..
        }) = init
            && let Some(mut mod_env_clone) = resolve_module_env(object, env)
            && let Some(RuntimeValue::SynthDefinition {
                params: formal_params,
                ..
            }) = mod_env_clone.get(method).cloned()
        {
            let method_lower = method.to_ascii_lowercase();
            if let Some(RuntimeValue::NodeRef(root)) = self.try_eval_user_defined(
                method,
                &method_lower,
                args,
                named_args.as_ref(),
                &mut mod_env_clone,
            ) {
                self.apply_definition_root_overrides(
                    &root,
                    &formal_params,
                    named_args.as_ref(),
                    env,
                );
                self.bind_generator_result(name, &root, env);
                return;
            }
        }
        let mut is_archetype_call = false;
        let mut plugin_ctor: Option<(&'static str, String)> = None;
        let inferred_module_type = if let Some(Expression::FunctionCall { callee, args, .. }) = init
        {
            let first_arg_str = args
                .first()
                .filter(|arg| {
                    !matches!(
                        arg,
                        Expression::FunctionCall { callee: fc, .. }
                            if matches!(
                                fc.to_ascii_lowercase().as_str(),
                                "resample" | "async_resample" | "voice" | "tts" | "ferris_voice" | "vocal"
                            )
                    )
                })
                .map(|arg| self.eval_expression(arg, env).as_str());
            if let Some((plugin_mod, plugin_path)) =
                routing_graph::resolve_external_plugin_constructor(
                    kind,
                    callee,
                    first_arg_str.as_deref(),
                )
            {
                is_archetype_call = true;
                plugin_ctor = Some((plugin_mod, plugin_path));
                Some(plugin_mod.to_string())
            } else if is_polysynth_archetype_callee(callee) {
                is_archetype_call = true;
                Some(MODULE_POLY_SYNTH.to_string())
            } else if crate::audio_engine_bridge::is_known_audio_module(callee)
                && !crate::audio_engine_bridge::is_bus_constructor(callee)
                && !matches!(
                    callee.to_ascii_lowercase().as_str(),
                    "voice" | "tts" | "ferris_voice" | "vocal" | "resample" | "async_resample"
                )
            {
                is_archetype_call = true;
                Some(crate::audio_engine_bridge::resolve_canonical_module(callee))
            } else {
                None
            }
        } else {
            None
        };

        if matches!(
            kind,
            KW_SYNTH
                | KW_FILTER
                | KW_EFFECT
                | KW_SAMPLE
                | "drums"
                | "drum"
                | "drumkit"
                | "kit_voice"
                | "fx"
                | "inst"
                | "instrument"
                | "plugin"
        ) || module_type.is_some()
            || config.is_some()
            || is_archetype_call
        {
            let mut mod_type = module_type
                .map(crate::audio_engine_bridge::resolve_canonical_module)
                .or(inferred_module_type)
                .unwrap_or_else(|| match kind {
                    KW_SYNTH | "inst" | "instrument" => MODULE_POLY_SYNTH.to_string(),
                    "drums" | "drum" | "drumkit" | "kit_voice" => MODULE_DRUM_MACHINE.to_string(),
                    KW_FILTER => MODULE_LADDER_FILTER.to_string(),
                    KW_SAMPLE => MODULE_SAMPLER.to_string(),
                    "plugin" => crate::types::constants::MODULE_VST3.to_string(),
                    _ => MODULE_DELAY.to_string(),
                });

            let mut auto_create_filter = false;
            let mut video_shader_expr: Option<&Expression> = None;
            let mut video_sdf_expr: Option<&Expression> = None;
            let decl_conn_start = self.connections.len();

            let mut params = HashMap::new();
            if let Some(cfg) = config {
                let mut sorted_cfg: Vec<(&String, &Expression)> = cfg.iter().collect();
                sorted_cfg.sort_by_key(|(k, _)| k.as_str());
                for (k, v) in sorted_cfg {
                    if mod_type == audio_engine::modules::names::MODULE_VIDEO_OUT {
                        if matches!(k.as_str(), "shader" | "pixel_shader" | "shader_wgsl") {
                            video_shader_expr = Some(v);
                            continue;
                        }
                        if matches!(k.as_str(), "sdf" | "sdf_shader") {
                            video_sdf_expr = Some(v);
                            continue;
                        }
                    }
                    self.insert_evaluated_decl_param(&mod_type, name, k, v, &mut params, env);
                }
            }

            if let Some(Expression::FunctionCall {
                callee,
                args,
                named_args,
                ..
            }) = init
                && !crate::audio_engine_bridge::is_bus_constructor(callee)
                && !matches!(
                    callee.to_ascii_lowercase().as_str(),
                    "voice" | "tts" | "ferris_voice" | "vocal" | "resample" | "async_resample"
                )
            {
                let c = callee.to_ascii_lowercase();
                if let Some(waveform) = crate::audio_engine_bridge::waveform_for_callee(callee) {
                    params.insert(
                        crate::types::constants::PARAM_WAVEFORM.to_string(),
                        serde_json::json!(waveform),
                    );
                }
                if apply_polysynth_archetype_defaults(&c, &mut params) {
                    auto_create_filter = true;
                }

                if let Some(n_args) = named_args {
                    let mut sorted_n_args: Vec<(&String, &Expression)> = n_args.iter().collect();
                    sorted_n_args.sort_by_key(|(k, _)| k.as_str());
                    for (k, v) in sorted_n_args {
                        if mod_type == audio_engine::modules::names::MODULE_VIDEO_OUT {
                            if matches!(k.as_str(), "shader" | "pixel_shader" | "shader_wgsl") {
                                video_shader_expr = Some(v);
                                continue;
                            }
                            if matches!(k.as_str(), "sdf" | "sdf_shader") {
                                video_sdf_expr = Some(v);
                                continue;
                            }
                        }
                        if routing_graph::arg_requests_auto_filter(&mod_type, k) {
                            auto_create_filter = true;
                        }
                        self.insert_evaluated_decl_param(&mod_type, name, k, v, &mut params, env);
                    }
                }

                if matches!(
                    c.as_str(),
                    "drum"
                        | "drummachine"
                        | "kick"
                        | "snare"
                        | "clap"
                        | "hat"
                        | "hats"
                        | "perc"
                        | "ride"
                ) && plugin_ctor.is_none()
                {
                    let explicit_voice = if let Some(first_arg) = args.first() {
                        let v = self.eval_expression(first_arg, env);
                        Some(if let RuntimeValue::Str(s) = v {
                            s
                        } else {
                            v.as_str()
                        })
                    } else if matches!(
                        c.as_str(),
                        "kick" | "snare" | "clap" | "hat" | "hats" | "perc" | "ride"
                    ) {
                        Some(c)
                    } else if !params.contains_key(PARAM_TYPE)
                        && crate::theory::drum_voice_note(name).is_some()
                    {
                        Some(name.to_string())
                    } else {
                        None
                    };
                    if let Some(t_val) = explicit_voice {
                        params.insert(PARAM_TYPE.to_string(), serde_json::Value::from(t_val));
                    }
                    let call = crate::evaluator::positional_args::PositionalCall {
                        canonical: &mod_type,
                        callee,
                        args,
                        leading_variant_args: 1,
                    };
                    self.bind_positional_args_for_node(&call, Some(name), &mut params, env);
                } else if is_polysynth_archetype_callee(&c) {
                    if let Some(first_arg) = args.first() {
                        let v = self.eval_expression(first_arg, env);
                        params.insert("waveform".to_string(), v.to_json_val());
                    }
                } else if let Some((_, ref plugin_path)) = plugin_ctor {
                    if !plugin_path.is_empty() {
                        params.insert(
                            crate::types::constants::PARAM_PLUGIN_PATH.to_string(),
                            serde_json::json!(plugin_path),
                        );
                        if let Some(diag) = routing_graph::check_plugin_binary_warning(
                            plugin_path,
                            loc.line,
                            loc.column,
                        ) {
                            routing_graph::stamp_active_missing_policy(&mut params);
                            self.diagnostics.push(
                                crate::capabilities::frozen_tracks::settle_direct_track_error(
                                    name,
                                    diag,
                                    crate::capabilities::frozen_tracks::MissingCapabilityKind::PluginInstrument,
                                ),
                            );
                        }
                    }
                } else if matches!(
                    mod_type.as_str(),
                    crate::types::constants::MODULE_VST3 | crate::types::constants::MODULE_CLAP
                ) && let Some(first_arg) = args.first()
                {
                    let plugin_path = self.eval_expression(first_arg, env).as_str();
                    if !plugin_path.is_empty() {
                        params.insert(
                            crate::types::constants::PARAM_PLUGIN_PATH.to_string(),
                            serde_json::json!(plugin_path),
                        );
                        if let Some(diag) = routing_graph::check_plugin_binary_warning(
                            &plugin_path,
                            loc.line,
                            loc.column,
                        ) {
                            routing_graph::stamp_active_missing_policy(&mut params);
                            self.diagnostics.push(
                                crate::capabilities::frozen_tracks::settle_direct_track_error(
                                    name,
                                    diag,
                                    crate::capabilities::frozen_tracks::MissingCapabilityKind::PluginInstrument,
                                ),
                            );
                        }
                    }
                } else if matches!(
                    c.as_str(),
                    "multisample"
                        | "soundfont"
                        | "sfz"
                        | "rompler"
                        | "sampler"
                        | "sample"
                        | "granular"
                        | "wavetable"
                        | "audioclip"
                ) && let Some(first_arg) = args.first()
                {
                    let v = self.eval_expression(first_arg, env);
                    match v {
                        RuntimeValue::Object(map) => {
                            let zones_val =
                                self.resolve_multisample_zone_map(map, first_arg.location(), env);
                            params.insert("zones".to_string(), zones_val);
                        }
                        RuntimeValue::Str(s) => {
                            let resolved = self.resolve_sample_or_emit_diagnostic(
                                &s,
                                first_arg.location(),
                                env,
                            );
                            params.insert(PARAM_SAMPLE.to_string(), serde_json::json!(resolved));
                        }
                        RuntimeValue::NodeRef(ref src_id) => {
                            const RESAMPLE_NODE_PREFIX: &str = "resample_";
                            if let Some(src_cfg) = self.nodes.get(src_id) {
                                if mod_type == MODULE_SAMPLER {
                                    for (k, val_json) in &src_cfg.params {
                                        params.entry(k.clone()).or_insert_with(|| val_json.clone());
                                    }
                                } else if let Some(sample_val) = src_cfg.params.get(PARAM_SAMPLE) {
                                    params
                                        .entry(PARAM_SAMPLE.to_string())
                                        .or_insert_with(|| sample_val.clone());
                                }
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
                        }
                        _ => {}
                    }
                } else if mod_type == audio_engine::modules::names::MODULE_VIDEO_OUT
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
                    let call = crate::evaluator::positional_args::PositionalCall {
                        canonical: &mod_type,
                        callee,
                        args,
                        leading_variant_args: 1,
                    };
                    self.bind_positional_args_for_node(&call, Some(name), &mut params, env);
                } else if mod_type == audio_engine::modules::names::MODULE_OSC_OUT {
                    if let Some(first_arg) = args.first() {
                        let target_str = self.eval_expression(first_arg, env).as_str();
                        if !target_str.is_empty() {
                            params.insert("target".to_string(), serde_json::json!(target_str));
                        }
                    }
                    if let Some(second_arg) = args.get(1) {
                        let path_str = self.eval_expression(second_arg, env).as_str();
                        if !path_str.is_empty() {
                            params.insert("path".to_string(), serde_json::json!(path_str));
                        }
                    }
                } else if (mod_type == audio_engine::modules::names::MODULE_DMX_OUT
                    || mod_type == audio_engine::modules::names::MODULE_NET_DSP)
                    && let Some(first_arg) = args.first()
                {
                    let target_str = self.eval_expression(first_arg, env).as_str();
                    if !target_str.is_empty() {
                        params.insert("target".to_string(), serde_json::json!(target_str));
                    }
                } else if mod_type == audio_engine::modules::names::MODULE_SHM_OUT
                    && let Some(first_arg) = args.first()
                {
                    let name_str = self.eval_expression(first_arg, env).as_str();
                    if !name_str.is_empty() {
                        params.insert("name".to_string(), serde_json::json!(name_str));
                    }
                } else if mod_type == audio_engine::modules::names::MODULE_MIDI_OUTPUT
                    && let Some(first_arg) = args.first()
                {
                    let port_str = self.eval_expression(first_arg, env).as_str();
                    if !port_str.is_empty() {
                        params.insert("port".to_string(), serde_json::json!(port_str));
                    }
                } else {
                    let mut leading_variant_args = 0;
                    let mut first_was_mode_tag = false;
                    if mod_type == "PitchLock"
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
                            leading_variant_args = 1;
                            first_was_mode_tag = true;
                        }
                    }
                    let call = crate::evaluator::positional_args::PositionalCall {
                        canonical: &mod_type,
                        callee,
                        args,
                        leading_variant_args,
                    };
                    self.bind_positional_args_for_node(&call, Some(name), &mut params, env);
                    if mod_type == "PitchLock" {
                        self.apply_default_pitch_lock_key_and_scale(
                            &mut params,
                            first_was_mode_tag,
                        );
                    }
                }
            } else if let Some(init_expr) = init {
                let val = self.eval_expression(init_expr, env);
                if let RuntimeValue::NodeRef(ref root) = val {
                    if let Some(cfg) = config {
                        self.apply_config_overrides(
                            root,
                            cfg.iter().map(|(k, v)| (k.as_str(), v)),
                            env,
                        );
                    }
                    self.bind_generator_result(name, root, env);
                    return;
                } else if let RuntimeValue::Array(ref arr) = val
                    && matches!(
                        mod_type.as_str(),
                        crate::types::constants::MODULE_VST3 | crate::types::constants::MODULE_CLAP
                    )
                    && let Some(first_item) = arr.first()
                {
                    let plugin_path = first_item.as_str();
                    if !plugin_path.is_empty() {
                        params.insert(
                            crate::types::constants::PARAM_PLUGIN_PATH.to_string(),
                            serde_json::json!(plugin_path),
                        );
                        if let Some(diag) = routing_graph::check_plugin_binary_warning(
                            &plugin_path,
                            loc.line,
                            loc.column,
                        ) {
                            routing_graph::stamp_active_missing_policy(&mut params);
                            self.diagnostics.push(
                                crate::capabilities::frozen_tracks::settle_direct_track_error(
                                    name,
                                    diag,
                                    crate::capabilities::frozen_tracks::MissingCapabilityKind::PluginInstrument,
                                ),
                            );
                        }
                    }
                } else if let RuntimeValue::Object(obj) = val {
                    let mut sorted_obj: Vec<(String, RuntimeValue)> = obj.into_iter().collect();
                    sorted_obj.sort_by(|(a, _), (b, _)| a.cmp(b));
                    for (k, v) in sorted_obj {
                        routing_graph::insert_normalized_node_param(
                            &mod_type,
                            &k,
                            v,
                            false,
                            &mut params,
                        );
                    }
                }
            }

            if let Some(diag) =
                routing_graph::check_external_io_host_warning(&mod_type, loc.line, loc.column)
            {
                self.diagnostics.push(diag);
            }

            let ctor_hint = module_type.or(match init {
                Some(Expression::FunctionCall { callee, .. }) => Some(callee.as_str()),
                _ => None,
            });
            self.finalize_constructor_filter_topology(
                name,
                ctor_hint,
                decl_conn_start,
                &mut mod_type,
                &mut params,
            );

            if mod_type == MODULE_DRUM_MACHINE
                && !params.contains_key(PARAM_TYPE)
                && crate::theory::drum_voice_note(name).is_some()
            {
                params.insert(PARAM_TYPE.to_string(), serde_json::Value::from(name));
            }

            // Role-aware default fader gain (M2/R2): give a declared instrument a
            // musically balanced starting level (derived from its variable name /
            // role) unless the user set an explicit level themselves. Suppressed under
            // `automix: off`, which disables ALL auto role-gain (pre-automix behaviour).
            if !self.automix_off
                && routing_graph::is_generator_module(&mod_type)
                && !routing_graph::user_set_level(&params)
            {
                params.insert(
                    PARAM_GAIN.to_string(),
                    serde_json::json!(role_default_gain(role_from_name(name))),
                );
            }

            // FU3: reject a reserved output-terminal keyword used as the name of a
            // *generator*/instrument declaration (e.g. `let master = PolySynth { .. }`).
            if self.reject_generator_named_after_terminal(name, &mod_type, loc) {
                return;
            }

            let node_id = binding_node_id(name);

            self.connections
                .retain(|c| c.source_id != node_id || c.is_modulation);

            let is_gen = routing_graph::is_generator_module(&mod_type);

            if video_shader_expr.is_some() || video_sdf_expr.is_some() {
                params.insert("__target_node_id".to_string(), serde_json::json!(node_id));
                self.compile_and_attach_video_shader(
                    &mut params,
                    video_shader_expr,
                    video_sdf_expr,
                    env,
                    loc,
                );
            }

            if let Some(existing) = self.nodes.get_mut(node_id) {
                if module_type.is_some() && config.is_some() {
                    existing.params.clear();
                }
                existing.module_type = mod_type;
                for (k, v) in &params {
                    existing.params.insert(k.clone(), v.clone());
                }
            } else {
                self.nodes.insert(
                    node_id.to_string(),
                    AudioNodeConfig {
                        id: node_id.to_string(),
                        module_type: mod_type,
                        params: params.clone(),
                    },
                );
            }
            self.wire_referenced_stems(node_id);

            // Skip auto-filter if the node is not a generator or already has explicit audio routing.
            let module_drives_itself = self
                .nodes
                .get(node_id)
                .is_some_and(|n| routing_graph::module_exposes_port(&n.module_type, PARAM_DRIVE));
            let wants_filter = is_gen
                && (auto_create_filter
                    || params.contains_key(PARAM_LPF)
                    || (params.contains_key(PARAM_DRIVE) && !module_drives_itself));
            let is_filter_node = name.ends_with(AUTO_FILTER_SUFFIX);
            if wants_filter && !is_filter_node {
                let has_explicit_audio_routing = self
                    .connections
                    .iter()
                    .any(|c| c.source_id == name && !c.is_modulation);
                if !has_explicit_audio_routing {
                    let (cutoff_val, res_val, drive_val) =
                        Self::extract_auto_filter_params(&params);
                    self.strip_moved_auto_filter_params(name);

                    let filter_name =
                        self.attach_companion_auto_filter(name, cutoff_val, res_val, drive_val);

                    if let Some(lfo_id) = params
                        .get(PARAM_MOD)
                        .or_else(|| params.get(PARAM_LFO))
                        .and_then(serde_json::Value::as_str)
                    {
                        self.connections.push(AudioConnection::modulation(
                            lfo_id,
                            &filter_name,
                            PARAM_CUTOFF,
                        ));
                    }
                }
            }
            if let Some(root_node) = self.nodes.get_mut(name) {
                root_node.params.remove(
                    crate::evaluator::statements::preset_overrides::PARAM_DRIVE_MOD_SOURCES,
                );
            }

            env.set(name.to_string(), RuntimeValue::NodeRef(name.to_string()));
        } else if matches!(kind, KW_LET | KW_CONST) {
            let val = init.map_or(RuntimeValue::Number(0.0), |e| self.eval_expression(e, env));
            if let RuntimeValue::NodeRef(ref node_id) = val {
                self.bind_generator_result(name, node_id, env);
            } else if let RuntimeValue::SynthDefinition {
                name: ref def_name, ..
            } = val
            {
                let def_lower = def_name.to_ascii_lowercase();
                let mut temp_env = env.clone();
                temp_env.set(def_name.clone(), val.clone());
                if let Some(RuntimeValue::NodeRef(root)) =
                    self.try_eval_user_defined(def_name, &def_lower, &[], None, &mut temp_env)
                {
                    self.bind_generator_result(name, &root, env);
                } else {
                    env.set(name.to_string(), val);
                }
            } else {
                env.set(name.to_string(), val);
            }
        } else if kind == "seq"
            && let Some(init_expr) = init
        {
            let val = self.eval_expression(init_expr, env);
            env.set(name.to_string(), val);
        }
    }
}
