//! Filter cutoff sweeps (`.lpf`, `.hpf`, `.dive`, `.open`, `.close`), ADSR, and vibrato automation.

use super::{
    AudioNodeConfig, Environment, Evaluator, Expression, FILTER_DEVICE_POSITIONAL_ARGS,
    FILTER_SWEEP_ARG_KEYS, HashMap, KW_FILTER, METHOD_DJ, METHOD_DJ_FILTER, METHOD_HPF, METHOD_LPF,
    METHOD_WID, METHOD_WIDTH, MODULE_AMPLIFIER, PARAM_AMOUNT, PARAM_ATTACK, PARAM_CUTOFF,
    PARAM_DECAY, PARAM_DEPTH, PARAM_DRIVE, PARAM_DUR, PARAM_DURATION, PARAM_FREQUENCY, PARAM_FROM,
    PARAM_GAIN, PARAM_HPF_CUTOFF, PARAM_LFO_DEPTH, PARAM_LFO_RATE, PARAM_MIX, PARAM_PAN,
    PARAM_RATE, PARAM_RELEASE, PARAM_RESONANCE, PARAM_SPEED, PARAM_SUSTAIN, PARAM_TO, RuntimeValue,
    ToString, Vec, ZERO_LOOP_OFFSET, events_scheduling,
};

impl Evaluator {
    pub(crate) fn eval_auto_video_shader(
        &mut self,
        method_lower: &str,
        target_id: &str,
        obj: &RuntimeValue,
        args: &[Expression],
        env: &Environment,
    ) -> RuntimeValue {
        if let Some(first_arg) = args.first() {
            let is_sdf = matches!(method_lower, "sdf" | "sdf_shader");
            let loc = self.current_call_loc.clone();
            let mut shader_params = HashMap::new();
            self.compile_and_attach_video_shader(
                &mut shader_params,
                if is_sdf { None } else { Some(first_arg) },
                if is_sdf { Some(first_arg) } else { None },
                env,
                &loc,
            );
            if let Some(node_cfg) = self.nodes.get_mut(target_id) {
                for (k, v) in shader_params {
                    node_cfg.params.insert(k, v);
                }
            }
        }
        obj.clone()
    }

    /// True when `.gain(...)` or `.width(...)` / `.wid(...)` is a utility device-chain stage
    /// (`SPEC.md` §8.2, §9: inserting `Amplifier` or `StereoImager`) rather than a section/loop
    /// parameter automation, sweep, step sequence, or standalone bare-identifier generator setter.
    #[must_use]
    pub(crate) fn is_utility_device_chain_call(
        &self,
        object: &Expression,
        method_lower: &str,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &Environment,
    ) -> bool {
        if !matches!(method_lower, PARAM_GAIN | METHOD_WIDTH | METHOD_WID)
            || self.current_section_duration.is_some()
            || self.current_loop_offset > ZERO_LOOP_OFFSET
            || args.len() > FILTER_DEVICE_POSITIONAL_ARGS
            || named_args.is_some_and(|n| FILTER_SWEEP_ARG_KEYS.iter().any(|k| n.contains_key(*k)))
            || matches!(object, Expression::MemberAccess { .. })
        {
            return false;
        }
        if args.first().is_some_and(|first| {
            Self::is_ast_step_seq_arg(first)
                || matches!(first, Expression::Sweep { .. })
                || matches!(
                    first,
                    Expression::Identifier { name, .. }
                        if matches!(env.get(name.as_str()), Some(RuntimeValue::Array(_)))
                )
        }) {
            return false;
        }
        if self.nodes.get(target_id).is_some_and(|n| {
            crate::evaluator::routing_graph::is_non_audio_sink_module(&n.module_type)
        }) {
            return false;
        }
        if matches!(method_lower, METHOD_WIDTH | METHOD_WID) {
            return true;
        }
        if !matches!(object, Expression::Identifier { .. })
            || named_args.is_some_and(|n| n.contains_key(PARAM_PAN))
        {
            return true;
        }
        if self
            .nodes
            .get(target_id)
            .is_some_and(|n| !crate::evaluator::routing_graph::is_generator_module(&n.module_type))
        {
            return true;
        }
        let chain_tail = crate::evaluator::routing_graph::find_chain_tail(
            target_id,
            &self.nodes,
            &self.connections,
        );
        chain_tail != target_id
            && !chain_tail.ends_with(crate::evaluator::AUTO_FILTER_SUFFIX)
            && !chain_tail
                .contains(crate::evaluator::expressions::voice_and_resample::VOICE_POST_GAIN_TAG)
    }
    pub(crate) fn eval_auto_lpf(
        &mut self,
        target_id: &str,
        _obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let from_hz = if let Some(f) = named_args.and_then(|n| n.get(PARAM_FROM)) {
            self.eval_expression(f, env).as_f64()
        } else if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            self.current_param_value_at(target_id, PARAM_CUTOFF, self.current_loop_offset, 400.0)
        };
        let to_hz = if let Some(t) = named_args.and_then(|n| n.get(PARAM_TO)) {
            self.eval_expression(t, env).as_f64()
        } else if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else {
            3500.0
        };
        let duration_beats = if let Some(d) =
            named_args.and_then(|n| n.get(PARAM_DUR).or_else(|| n.get(PARAM_DURATION)))
        {
            self.eval_expression(d, env).as_f64()
        } else if let Some(third) = args.get(2) {
            self.eval_expression(third, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(16.0)
        };
        events_scheduling::schedule_filter_sweep(
            target_id,
            PARAM_CUTOFF,
            crate::evaluator::events_scheduling::FrequencyRamp {
                from_hz,
                to_hz,
                duration_beats,
            },
            self.current_loop_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_auto_hpf(
        &mut self,
        target_id: &str,
        _obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let from_hz = if let Some(f) = named_args.and_then(|n| n.get(PARAM_FROM)) {
            self.eval_expression(f, env).as_f64()
        } else if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            self.current_param_value_at(target_id, PARAM_HPF_CUTOFF, self.current_loop_offset, 20.0)
        };
        let to_hz = if let Some(t) = named_args.and_then(|n| n.get(PARAM_TO)) {
            self.eval_expression(t, env).as_f64()
        } else if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else {
            600.0
        };
        let duration_beats = if let Some(d) =
            named_args.and_then(|n| n.get(PARAM_DUR).or_else(|| n.get(PARAM_DURATION)))
        {
            self.eval_expression(d, env).as_f64()
        } else if let Some(third) = args.get(2) {
            self.eval_expression(third, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(16.0)
        };
        events_scheduling::schedule_filter_sweep(
            target_id,
            PARAM_HPF_CUTOFF,
            crate::evaluator::events_scheduling::FrequencyRamp {
                from_hz,
                to_hz,
                duration_beats,
            },
            self.current_loop_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_auto_dive(
        &mut self,
        target_id: &str,
        _obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let filter_target = self.find_filter_in_chain(target_id);
        let from_hz = if let Some(f) = named_args.and_then(|n| n.get(PARAM_FROM)) {
            self.eval_expression(f, env).as_f64()
        } else if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            self.current_param_value_at(
                &filter_target,
                PARAM_CUTOFF,
                self.current_loop_offset,
                3500.0,
            )
        };
        let to_hz = if let Some(t) = named_args.and_then(|n| n.get(PARAM_TO)) {
            self.eval_expression(t, env).as_f64()
        } else if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else {
            400.0
        };
        let duration_beats = if let Some(d) =
            named_args.and_then(|n| n.get(PARAM_DUR).or_else(|| n.get(PARAM_DURATION)))
        {
            self.eval_expression(d, env).as_f64()
        } else if let Some(third) = args.get(2) {
            self.eval_expression(third, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(4.0)
        };
        events_scheduling::schedule_filter_sweep(
            &filter_target,
            PARAM_CUTOFF,
            crate::evaluator::events_scheduling::FrequencyRamp {
                from_hz,
                to_hz,
                duration_beats,
            },
            self.current_loop_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_auto_open(
        &mut self,
        target_id: &str,
        _obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let filter_target = self.find_filter_in_chain(target_id);
        let from_hz = if let Some(f) = named_args.and_then(|n| n.get(PARAM_FROM)) {
            self.eval_expression(f, env).as_f64()
        } else if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            self.current_param_value_at(
                &filter_target,
                PARAM_CUTOFF,
                self.current_loop_offset,
                400.0,
            )
        };
        let to_hz = if let Some(t) = named_args.and_then(|n| n.get(PARAM_TO)) {
            self.eval_expression(t, env).as_f64()
        } else if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else {
            5000.0
        };
        let duration_beats = if let Some(d) =
            named_args.and_then(|n| n.get(PARAM_DUR).or_else(|| n.get(PARAM_DURATION)))
        {
            self.eval_expression(d, env).as_f64()
        } else if let Some(third) = args.get(2) {
            self.eval_expression(third, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(8.0)
        };
        events_scheduling::schedule_filter_sweep(
            &filter_target,
            PARAM_CUTOFF,
            crate::evaluator::events_scheduling::FrequencyRamp {
                from_hz,
                to_hz,
                duration_beats,
            },
            self.current_loop_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_auto_close(
        &mut self,
        target_id: &str,
        _obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let filter_target = self.find_filter_in_chain(target_id);
        let from_hz = if let Some(f) = named_args.and_then(|n| n.get(PARAM_FROM)) {
            self.eval_expression(f, env).as_f64()
        } else if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            self.current_param_value_at(
                &filter_target,
                PARAM_CUTOFF,
                self.current_loop_offset,
                5000.0,
            )
        };
        let to_hz = if let Some(t) = named_args.and_then(|n| n.get(PARAM_TO)) {
            self.eval_expression(t, env).as_f64()
        } else if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else {
            400.0
        };
        let duration_beats = if let Some(d) =
            named_args.and_then(|n| n.get(PARAM_DUR).or_else(|| n.get(PARAM_DURATION)))
        {
            self.eval_expression(d, env).as_f64()
        } else if let Some(third) = args.get(2) {
            self.eval_expression(third, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(8.0)
        };
        events_scheduling::schedule_filter_sweep(
            &filter_target,
            PARAM_CUTOFF,
            crate::evaluator::events_scheduling::FrequencyRamp {
                from_hz,
                to_hz,
                duration_beats,
            },
            self.current_loop_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_auto_adsr(
        &mut self,
        target_id: &str,
        _obj: &RuntimeValue,
        _args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        if let Some(att) = named_args.and_then(|n| n.get(PARAM_ATTACK).or_else(|| n.get("a"))) {
            let v = self.eval_expression(att, env).as_f64();
            if let Some(n) = self.nodes.get_mut(target_id) {
                n.params
                    .insert(PARAM_ATTACK.to_string(), serde_json::json!(v));
            }
        }
        if let Some(dec) = named_args.and_then(|n| n.get(PARAM_DECAY).or_else(|| n.get("d"))) {
            let v = self.eval_expression(dec, env).as_f64();
            if let Some(n) = self.nodes.get_mut(target_id) {
                n.params
                    .insert(PARAM_DECAY.to_string(), serde_json::json!(v));
            }
        }
        if let Some(sus) = named_args.and_then(|n| n.get(PARAM_SUSTAIN).or_else(|| n.get("s"))) {
            let v = self.eval_expression(sus, env).as_f64();
            if let Some(n) = self.nodes.get_mut(target_id) {
                n.params
                    .insert(PARAM_SUSTAIN.to_string(), serde_json::json!(v));
            }
        }
        if let Some(rel) = named_args.and_then(|n| n.get(PARAM_RELEASE).or_else(|| n.get("r"))) {
            let v = self.eval_expression(rel, env).as_f64();
            if let Some(n) = self.nodes.get_mut(target_id) {
                n.params
                    .insert(PARAM_RELEASE.to_string(), serde_json::json!(v));
            }
        }
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_auto_envelope_param(
        &mut self,
        method_lower: &str,
        target_id: &str,
        _obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let val = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else if let Some(named) = named_args.and_then(|n| n.get("val").or_else(|| n.get("value")))
        {
            self.eval_expression(named, env).as_f64()
        } else {
            0.5
        };
        if let Some(n) = self.nodes.get_mut(target_id) {
            n.params
                .insert(method_lower.to_string(), serde_json::json!(val));
        }
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_auto_vibrato(
        &mut self,
        target_id: &str,
        _obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let rate = if let Some(r) =
            named_args.and_then(|n| n.get(PARAM_RATE).or_else(|| n.get(PARAM_SPEED)))
        {
            self.eval_expression(r, env).as_f64()
        } else if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            5.5
        };
        let depth = if let Some(d) =
            named_args.and_then(|n| n.get(PARAM_DEPTH).or_else(|| n.get(PARAM_AMOUNT)))
        {
            self.eval_expression(d, env).as_f64()
        } else if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else {
            0.35
        };
        if let Some(n) = self.nodes.get_mut(target_id) {
            n.params
                .insert(PARAM_LFO_RATE.to_string(), serde_json::json!(rate));
            n.params
                .insert(PARAM_LFO_DEPTH.to_string(), serde_json::json!(depth));
        }
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_freq_or_param_val(
        &mut self,
        expr: &Expression,
        is_freq: bool,
        env: &mut Environment,
    ) -> f64 {
        let mut v = self.eval_expression(expr, env);
        if is_freq {
            if matches!(expr, Expression::NoteLiteral { .. }) {
                v = RuntimeValue::Number(crate::theory::midi_to_freq(v.as_f64()));
            } else if let RuntimeValue::Str(ref s) = v
                && let Some(n) = crate::theory::parse_note(s)
            {
                v = RuntimeValue::Number(n.freq);
            }
        }
        v.as_f64()
    }

    pub(crate) fn eval_auto_cutoff_shortcuts(
        &mut self,
        object: &Expression,
        method_lower: &str,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let has_sweep =
            named_args.is_some_and(|n| n.contains_key(PARAM_FROM) || n.contains_key(PARAM_TO));
        if has_sweep {
            let param_name = Self::canonical_automation_param_alias(method_lower);
            let resolved_tgt = self.resolve_member_param_node(object, target_id, &param_name);
            let synthetic_obj = RuntimeValue::ParamTarget {
                node_id: resolved_tgt,
                param_name,
            };
            return Some(self.eval_auto_ramp(target_id, &synthetic_obj, args, named_args, env));
        }

        if let Some(first) = args
            .first()
            .or_else(|| named_args.and_then(|n| n.get(method_lower).or_else(|| n.get("value"))))
        {
            let key_owned = Self::canonical_automation_param_alias(method_lower);
            let key = key_owned.as_str();
            let resolved_tgt = self.resolve_member_param_node(object, target_id, key);
            if Self::is_ast_step_seq_arg(first) {
                return self.dispatch_param_step_seq(
                    (method_lower, target_id, &resolved_tgt, key),
                    first,
                    named_args,
                    env,
                );
            }
            let module_type = self
                .nodes
                .get(&resolved_tgt)
                .map_or_else(alloc::string::String::new, |node| node.module_type.clone());
            let mut val = if matches!(method_lower, "gain_db" | "db") {
                let db_val = self.eval_expression(first, env).as_f64();
                if let Some(node) = self.nodes.get_mut(&resolved_tgt) {
                    node.params
                        .insert("gain_db".to_string(), serde_json::json!(db_val));
                }
                RuntimeValue::Number(f64::from(audio_engine::fast_math::db_to_linear(
                    db_val as f32,
                )))
            } else {
                let raw = self.eval_param_value(&module_type, key, first, env);
                crate::evaluator::positional_args::normalize_drum_semitone_runtime_val(
                    &module_type,
                    key,
                    first,
                    raw,
                )
            };
            if matches!(val, RuntimeValue::Array(_)) {
                return self.dispatch_param_step_seq(
                    (method_lower, target_id, &resolved_tgt, key),
                    first,
                    named_args,
                    env,
                );
            }
            if method_lower == "cutoff" {
                if matches!(first, Expression::NoteLiteral { .. }) {
                    val = RuntimeValue::Number(crate::theory::midi_to_freq(val.as_f64()));
                } else if let RuntimeValue::Str(ref s) = val
                    && let Some(n) = crate::theory::parse_note(s)
                {
                    val = RuntimeValue::Number(n.freq);
                }
            } else if let RuntimeValue::Str(ref s) = val
                && let Some((_, num)) =
                    crate::audio_engine_bridge::resolve_video_out_tag_value(key, s)
            {
                val = RuntimeValue::Number(f64::from(num));
            }
            let is_video_param = matches!(
                key,
                "palette"
                    | "spectrum_mode"
                    | "scope_mode"
                    | "color_theme"
                    | "hue_shift"
                    | "mirror_mode"
                    | "bloom"
                    | "kaleidoscope"
                    | "reactivity"
                    | "camera_shake"
                    | "zoom"
                    | "rotation"
                    | "aberration"
                    | "vignette"
                    | "speed"
                    | "contrast"
                    | "strobe"
                    | "morph"
                    | "target_scene"
                    | "scene_mix"
                    | "transition_mode"
            );
            if is_video_param
                && (self.current_loop_offset > 0.0 || self.current_section_duration.is_some())
                && let RuntimeValue::Number(num_val) = val
            {
                if self.current_loop_offset == 0.0
                    && let Some(node) = self.nodes.get_mut(&resolved_tgt)
                {
                    node.params.insert(key.to_string(), val.to_json_val());
                }
                let dur = self.current_section_duration.unwrap_or(16.0);
                events_scheduling::schedule_automation(
                    &resolved_tgt,
                    key,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: num_val,
                        to: num_val,
                        duration_beats: dur,
                        curve: super::METHOD_STEP,
                    },
                    self.current_loop_offset,
                    &mut self.events,
                    &mut self.current_loop_duration,
                );
            } else if let Some(node) = self.nodes.get_mut(&resolved_tgt) {
                node.params.insert(key.to_string(), val.to_json_val());
            }
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }
        None
    }

    pub(crate) fn eval_auto_eq_band(
        &mut self,
        method_lower: &str,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let freq_opt = named_args
            .and_then(|n| {
                n.get("freq")
                    .or_else(|| n.get(PARAM_FREQUENCY))
                    .or_else(|| n.get(PARAM_CUTOFF))
            })
            .or_else(|| args.first())
            .map(|e| self.eval_freq_or_param_val(e, true, env));
        let gain_opt = named_args
            .and_then(|n| {
                n.get(PARAM_GAIN)
                    .or_else(|| n.get("gain_db"))
                    .or_else(|| n.get("db"))
            })
            .or_else(|| args.get(1))
            .map(|e| self.eval_expression(e, env).as_f64());

        let eq_target = self
            .find_device_in_chain(target_id, "eq")
            .unwrap_or_else(|| self.find_filter_in_chain(target_id));
        if let Some(node) = self.nodes.get_mut(&eq_target) {
            if let Some(f) = freq_opt {
                node.params
                    .insert(alloc::format!("{method_lower}_freq"), serde_json::json!(f));
                if method_lower == "band1" {
                    node.params
                        .insert("mid_freq".to_string(), serde_json::json!(f));
                    node.params
                        .insert(PARAM_CUTOFF.to_string(), serde_json::json!(f));
                }
            }
            if let Some(g) = gain_opt {
                node.params
                    .insert(alloc::format!("{method_lower}_gain"), serde_json::json!(g));
                match method_lower {
                    "band1" => {
                        node.params
                            .insert("low_gain".to_string(), serde_json::json!(g));
                        node.params
                            .insert("peak1_gain".to_string(), serde_json::json!(g));
                    }
                    "band2" => {
                        node.params
                            .insert("mid_gain".to_string(), serde_json::json!(g));
                        node.params
                            .insert("peak1_gain".to_string(), serde_json::json!(g));
                    }
                    _ => {
                        node.params
                            .insert("high_gain".to_string(), serde_json::json!(g));
                    }
                }
            }
        }
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_auto_osc(
        &mut self,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        if let Some(wave_expr) = named_args
            .and_then(|n| n.get("wave").or_else(|| n.get("waveform")))
            .or_else(|| args.first())
        {
            let wave_val = self.eval_expression(wave_expr, env).as_str();
            let resolved_tgt = self.resolve_chain_param_node(target_id, "waveform");
            if let Some(node) = self.nodes.get_mut(&resolved_tgt) {
                node.params
                    .insert("waveform".to_string(), serde_json::json!(wave_val));
            }
        }
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_auto_morph_xy(
        &mut self,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let cutoff_opt = named_args
            .and_then(|n| {
                n.get(PARAM_CUTOFF)
                    .or_else(|| n.get("cut"))
                    .or_else(|| n.get("x"))
            })
            .or_else(|| args.first())
            .map(|e| {
                let raw = self.eval_freq_or_param_val(e, true, env);
                if raw <= 1.0 {
                    80.0 + raw.clamp(0.0, 1.0) * 7920.0
                } else {
                    raw
                }
            });
        let res_opt = named_args
            .and_then(|n| {
                n.get("res")
                    .or_else(|| n.get(PARAM_RESONANCE))
                    .or_else(|| n.get("y"))
            })
            .or_else(|| args.get(1))
            .map(|e| self.eval_expression(e, env).as_f64().clamp(0.0, 1.0));
        let return_opt = named_args
            .and_then(|n| {
                n.get("return")
                    .or_else(|| n.get("reverb_return"))
                    .or_else(|| n.get(PARAM_MIX))
            })
            .or_else(|| args.get(2))
            .map(|e| self.eval_expression(e, env).as_f64().clamp(0.0, 1.0));
        let drive_opt = named_args
            .and_then(|n| n.get(PARAM_DRIVE))
            .map(|e| self.eval_expression(e, env).as_f64().clamp(0.0, 1.0));

        let filter_tgt = self.find_filter_in_chain(target_id);
        if let Some(node) = self.nodes.get_mut(&filter_tgt) {
            if let Some(cut) = cutoff_opt {
                node.params
                    .insert(PARAM_CUTOFF.to_string(), serde_json::json!(cut));
            }
            if let Some(res) = res_opt {
                node.params
                    .insert(PARAM_RESONANCE.to_string(), serde_json::json!(res));
            }
        }
        if let Some(drive_val) = drive_opt
            && let Some(node) = self.nodes.get_mut(target_id)
        {
            node.params
                .insert(PARAM_DRIVE.to_string(), serde_json::json!(drive_val));
        }
        if let Some(ret) = return_opt
            && let Some(rev_tgt) = self.find_device_in_chain(target_id, "reverb")
            && let Some(node) = self.nodes.get_mut(&rev_tgt)
        {
            node.params
                .insert(PARAM_MIX.to_string(), serde_json::json!(ret));
        }
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_auto_send(
        &mut self,
        target_id: &str,
        _obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let (bus_opt, send_amount) = if let Some(first) = args.first() {
            let v = self.eval_expression(first, env);
            match v {
                RuntimeValue::NodeRef(ref bus) | RuntimeValue::Str(ref bus) => {
                    let amt = args.get(1).map_or(0.35, |a| {
                        self.eval_param_value(MODULE_AMPLIFIER, PARAM_GAIN, a, env)
                            .as_f64()
                    });
                    (Some(bus.clone()), amt)
                }
                RuntimeValue::Number(_) => (
                    None,
                    self.eval_param_value(MODULE_AMPLIFIER, PARAM_GAIN, first, env)
                        .as_f64(),
                ),
                _ => (None, 0.35),
            }
        } else {
            let bus = named_args
                .and_then(|n| n.get(PARAM_TO).or_else(|| n.get("bus")))
                .map(|e| self.eval_expression(e, env).as_str());
            let amt = named_args
                .and_then(|n| {
                    n.get("amt")
                        .or_else(|| n.get(PARAM_AMOUNT))
                        .or_else(|| n.get(PARAM_GAIN))
                })
                .map_or(0.35, |e| {
                    self.eval_param_value(MODULE_AMPLIFIER, PARAM_GAIN, e, env)
                        .as_f64()
                });
            (bus, amt)
        };

        let send_amount = if send_amount < 0.0 {
            f64::from(audio_engine::fast_math::db_to_linear(send_amount as f32))
        } else {
            send_amount
        };

        let send_id = alloc::format!("{}_send_{}", target_id, self.inline_counter);
        self.inline_counter += 1;
        let mut params = HashMap::new();
        params.insert(PARAM_GAIN.to_string(), serde_json::json!(send_amount));
        self.nodes.insert(
            send_id.clone(),
            crate::types::AudioNodeConfig {
                id: send_id.clone(),
                module_type: MODULE_AMPLIFIER.to_string(),
                params,
            },
        );
        self.connections.push(super::AudioConnection::audio(
            target_id.to_string(),
            send_id.clone(),
        ));

        if let Some(bus) = bus_opt {
            let entry = self.resolve_audio_chain_entry(&bus, &send_id);
            self.connections
                .push(super::AudioConnection::audio(send_id, entry));
            return RuntimeValue::NodeRef(target_id.to_string());
        }

        RuntimeValue::NodeRef(send_id)
    }

    pub(crate) fn eval_auto_set(
        &mut self,
        _method_lower: &str,
        target_id: &str,
        obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        if let RuntimeValue::ParamTarget {
            node_id,
            param_name,
        } = obj
        {
            let module_type = self
                .nodes
                .get(node_id)
                .map_or_else(alloc::string::String::new, |node| node.module_type.clone());
            let val_expr = args
                .first()
                .or_else(|| named_args.and_then(|n| n.get("val").or_else(|| n.get("value"))));
            let val = if let Some(expr) = val_expr {
                let raw_val = self.eval_param_value(&module_type, param_name, expr, env);
                let raw = crate::evaluator::positional_args::normalize_drum_semitone_runtime_val(
                    &module_type,
                    param_name,
                    expr,
                    raw_val,
                );
                crate::evaluator::routing_graph::resolve_symbolic_enum_param(
                    &module_type,
                    param_name,
                    &raw,
                )
                .unwrap_or_else(|| raw.as_f64())
            } else {
                0.0
            };
            if let Some(node) = self.nodes.get_mut(node_id) {
                node.params
                    .insert(param_name.clone(), serde_json::json!(val));
            }
            return RuntimeValue::NodeRef(node_id.clone());
        }

        let module_type = self
            .nodes
            .get(target_id)
            .map_or_else(alloc::string::String::new, |node| node.module_type.clone());
        let mut updates = Vec::new();
        if let Some(named) = named_args {
            for (k, expr) in named {
                let raw_val = self.eval_param_value(&module_type, k, expr, env);
                let val = crate::evaluator::positional_args::normalize_drum_semitone_runtime_val(
                    &module_type,
                    k,
                    expr,
                    raw_val,
                );
                let val = crate::evaluator::coerce_freq_param_value(k, Some(expr), val);
                updates.push((k.clone(), val.to_json_val()));
            }
        }
        if let Some(first_expr) = args.first() {
            let val = self.eval_expression(first_expr, env);
            if let RuntimeValue::Object(obj) = val {
                for (k, v) in obj {
                    updates.push((k, v.to_json_val()));
                }
            } else if let Some(second_expr) = args.get(1) {
                let p_name = val.as_str();
                let p_val = self.eval_param_value(&module_type, &p_name, second_expr, env);
                updates.push((p_name, p_val.to_json_val()));
            }
        }

        if let Some(node) = self.nodes.get_mut(target_id) {
            for (k, v) in updates {
                node.params.insert(k, v);
            }
        }
        RuntimeValue::NodeRef(target_id.to_string())
    }
}

#[cfg(test)]
mod tests {
    use crate::compile;

    #[test]
    fn test_lpf_and_hpf_automation_schedules_cutoff_events() {
        let res = compile(
            r#"lead = PolySynth(cutoff: 400hz)
lead.lpf(from: 300hz, to: 3200hz, dur: 4beats)
lead [C4]"#,
        );
        let g = res.graph.expect("compiled graph");
        assert!(
            g.events
                .iter()
                .any(|e| e.target_id == "lead" && e.event_type == "automate")
        );
    }
}

mod dynamic_fx_chain;
