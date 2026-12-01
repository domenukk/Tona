//! Filter-sweep and inline LFO-module automation helpers extracted from `automation/mod.rs`.

use alloc::string::{String, ToString};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        Evaluator,
        constants::{
            MODULE_LFO, PARAM_AMOUNT, PARAM_CURVE, PARAM_CUTOFF, PARAM_DEPTH, PARAM_DUR,
            PARAM_DURATION, PARAM_FREQ, PARAM_FROM, PARAM_RATE, PARAM_SHAPE, PARAM_SPEED, PARAM_TO,
            PARAM_WAVE, PARAM_WAVEFORM, WAVE_SINE,
        },
        events_scheduling,
        values::{Environment, RuntimeValue},
    },
    types::{AudioConnection, AudioNodeConfig, Expression},
};

const DEFAULT_FILTER_FROM_HZ: f64 = 500.0;
const DEFAULT_FILTER_TO_HZ: f64 = 6000.0;
const DEFAULT_SECTION_BEATS: f64 = 16.0;
const DEFAULT_LFO_RATE_HZ: f64 = 0.25;
const DEFAULT_LFO_DEPTH: f64 = 1000.0;
const DEFAULT_LFO_NODE_DEPTH: f64 = 1.0;
const SHAPE_ARG_OFFSET: usize = 2;
const DEPTH_ARG_OFFSET: usize = 1;
const CURVE_EXP_NAME: &str = "exp";
const KEY_LEN: &str = "len";
const KEY_TARGET: &str = "target";
const KEY_PARAM: &str = "param";
const KEY_AMT: &str = "amt";

impl Evaluator {
    pub(crate) fn eval_auto_filter(
        &mut self,
        target_id: &str,
        obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let (tgt, param_name) = match obj {
            RuntimeValue::ParamTarget {
                node_id,
                param_name,
            } => (node_id.clone(), param_name.clone()),
            RuntimeValue::NodeRef(id) => (id.clone(), PARAM_CUTOFF.to_string()),
            _ => (target_id.to_string(), PARAM_CUTOFF.to_string()),
        };

        let from_val = if let Some(from_expr) = named_args.and_then(|n| n.get(PARAM_FROM)) {
            self.eval_expression(from_expr, env).as_f64()
        } else {
            DEFAULT_FILTER_FROM_HZ
        };

        let to_val = if let Some(to_expr) = named_args.and_then(|n| n.get(PARAM_TO)) {
            self.eval_expression(to_expr, env).as_f64()
        } else if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            DEFAULT_FILTER_TO_HZ
        };

        let duration_beats = if let Some(dur_expr) = named_args.and_then(|n| {
            n.get(PARAM_DUR)
                .or_else(|| n.get(PARAM_DURATION))
                .or_else(|| n.get(KEY_LEN))
        }) {
            self.eval_expression(dur_expr, env).as_f64()
        } else {
            self.current_section_duration
                .unwrap_or(DEFAULT_SECTION_BEATS)
        };

        let curve = if let Some(c_expr) =
            named_args.and_then(|n| n.get(PARAM_CURVE).or_else(|| n.get(PARAM_SHAPE)))
        {
            self.eval_expression(c_expr, env).as_str()
        } else {
            CURVE_EXP_NAME.to_string()
        };

        events_scheduling::schedule_automation(
            &tgt,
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
        RuntimeValue::NodeRef(tgt)
    }

    pub(crate) fn eval_auto_lfo_module(
        &mut self,
        target_id: &str,
        obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let (tgt, param_name, arg_offset) =
            self.resolve_auto_lfo_target(target_id, obj, args, named_args, env);

        let shape = named_args
            .and_then(|n| {
                n.get(PARAM_SHAPE)
                    .or_else(|| n.get(PARAM_WAVE))
                    .or_else(|| n.get(PARAM_WAVEFORM))
            })
            .or_else(|| args.get(arg_offset + SHAPE_ARG_OFFSET))
            .map_or_else(
                || WAVE_SINE.to_string(),
                |e| self.eval_expression(e, env).as_str(),
            );
        let rate = named_args
            .and_then(|n| {
                n.get(PARAM_RATE)
                    .or_else(|| n.get(PARAM_FREQ))
                    .or_else(|| n.get(PARAM_SPEED))
            })
            .or_else(|| args.get(arg_offset))
            .map_or(DEFAULT_LFO_RATE_HZ, |e| {
                self.eval_param_value(MODULE_LFO, PARAM_RATE, e, env)
                    .as_f64()
            });
        let depth = named_args
            .and_then(|n| {
                n.get(PARAM_DEPTH)
                    .or_else(|| n.get(KEY_AMT))
                    .or_else(|| n.get(PARAM_AMOUNT))
            })
            .or_else(|| args.get(arg_offset + DEPTH_ARG_OFFSET))
            .map_or(DEFAULT_LFO_DEPTH, |e| self.eval_expression(e, env).as_f64());

        self.inline_counter += 1;
        let lfo_id = alloc::format!("lfo_{}", self.inline_counter);
        let mut lfo_params = HashMap::new();
        lfo_params.insert(PARAM_SHAPE.to_string(), serde_json::json!(shape));
        lfo_params.insert(PARAM_RATE.to_string(), serde_json::json!(rate));
        lfo_params.insert(
            PARAM_DEPTH.to_string(),
            serde_json::json!(DEFAULT_LFO_NODE_DEPTH),
        );

        self.nodes.insert(
            lfo_id.clone(),
            AudioNodeConfig {
                id: lfo_id.clone(),
                module_type: MODULE_LFO.to_string(),
                params: lfo_params,
            },
        );

        self.connections.push(AudioConnection {
            source_id: lfo_id,
            source_port: None,
            target_id: tgt.clone(),
            is_modulation: true,
            target_param: Some(param_name),
            mod_amount: Some(depth),
            mod_offset: None,
            mod_via: None,
        });

        RuntimeValue::NodeRef(tgt)
    }

    fn resolve_auto_lfo_target(
        &mut self,
        target_id: &str,
        obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> (String, String, usize) {
        let mut arg_offset = 0_usize;
        let (tgt, param_name) = match obj {
            RuntimeValue::ParamTarget {
                node_id,
                param_name,
            } => (
                node_id.clone(),
                Self::canonical_automation_param_alias(param_name),
            ),
            RuntimeValue::NodeRef(id) => {
                let explicit_param = if let Some(target_expr) =
                    named_args.and_then(|n| n.get(KEY_TARGET).or_else(|| n.get(KEY_PARAM)))
                {
                    Some(self.eval_expression(target_expr, env).as_str())
                } else if let Some(first_expr) = args.first()
                    && matches!(
                        first_expr,
                        Expression::StringLiteral { .. }
                            | Expression::Identifier { .. }
                            | Expression::SymbolTag { .. }
                    )
                {
                    arg_offset = 1;
                    Some(self.eval_expression(first_expr, env).as_str())
                } else {
                    None
                };
                let p = explicit_param.unwrap_or_else(|| PARAM_CUTOFF.to_string());
                let resolved = self.resolve_chain_param_node(id, &p);
                (resolved, p)
            }
            _ => (
                self.find_filter_in_chain(target_id),
                PARAM_CUTOFF.to_string(),
            ),
        };
        (tgt, param_name, arg_offset)
    }

    pub(super) fn eval_auto_val_item(
        &mut self,
        expr: &Expression,
        (canonical_mod, param_name): (&str, &str),
        is_freq: bool,
        resolved_scene: &mut bool,
        env: &mut Environment,
    ) -> f64 {
        const PARAM_MORPH: &str = "morph";
        const PARAM_PALETTE: &str = "palette";
        let v = self.eval_expression(expr, env);
        if let Some(num) = crate::evaluator::routing_graph::resolve_symbolic_enum_param(
            canonical_mod,
            param_name,
            &v,
        ) {
            return num;
        }
        if let RuntimeValue::Str(ref s) = v {
            if let Some(num) =
                crate::audio_engine_bridge::instrument_params::resolve_registry_enum_tag(
                    canonical_mod,
                    param_name,
                    s,
                )
            {
                return f64::from(num);
            }
            if let Some((_, num)) = crate::audio_engine_bridge::resolve_video_out_tag_value(
                param_name, s,
            )
            .or_else(|| {
                (param_name == PARAM_MORPH)
                    .then(|| {
                        crate::audio_engine_bridge::resolve_video_out_tag_value(PARAM_PALETTE, s)
                    })
                    .flatten()
            }) {
                if param_name == PARAM_MORPH {
                    *resolved_scene = true;
                }
                return f64::from(num);
            }
        }
        self.eval_freq_or_param_val(expr, is_freq, env)
    }

    pub(super) fn finalize_inline_filter_stage(
        method_lower: &str,
        canonical_mod: &mut String,
        params: &mut HashMap<String, serde_json::Value>,
    ) {
        const DEFAULT_BANDPASS_FILTER_TYPE: f32 = 2.0;
        const DEFAULT_NOTCH_FILTER_TYPE: f32 = 3.0;
        const KEY_FILTER_TYPE: &str = "filter_type";
        const KEY_TYPE: &str = "type";
        const KEY_MODE: &str = "mode";

        let family =
            crate::audio_engine_bridge::FilterResponseFamily::from_stage_name(method_lower);
        if crate::audio_engine_bridge::instrument_params::is_filter_topology_module(canonical_mod)
            && let Some(tag) = params
                .get(KEY_TYPE)
                .and_then(serde_json::Value::as_str)
                .or_else(|| params.get(KEY_MODE).and_then(serde_json::Value::as_str))
                .or_else(|| {
                    params
                        .get(KEY_FILTER_TYPE)
                        .and_then(serde_json::Value::as_str)
                })
                .map(str::to_string)
            && let Some((target_mod, fid)) =
                crate::audio_engine_bridge::resolve_filter_topology_with_family(
                    canonical_mod,
                    family,
                    &tag,
                )
        {
            *canonical_mod = target_mod.to_string();
            params.insert(KEY_FILTER_TYPE.to_string(), serde_json::Value::from(fid));
            params.remove(KEY_TYPE);
            params.remove(KEY_MODE);
        } else if *canonical_mod == crate::types::constants::MODULE_LOW_PASS
            && (params.contains_key(crate::evaluator::constants::PARAM_DRIVE)
                || params.contains_key("drv"))
        {
            *canonical_mod = crate::types::constants::MODULE_LADDER_FILTER.to_string();
            if let Some(drv_val) = params.remove("drv") {
                params
                    .entry(crate::evaluator::constants::PARAM_DRIVE.to_string())
                    .or_insert(drv_val);
            }
            if let Some(q_val) = params.remove("q")
                && !params.contains_key(crate::types::constants::PARAM_RESONANCE)
                && !params.contains_key(crate::types::constants::PARAM_RES)
            {
                params.insert(crate::types::constants::PARAM_RESONANCE.to_string(), q_val);
            }
        }
        match family {
            crate::audio_engine_bridge::FilterResponseFamily::BandPass => {
                params
                    .entry(KEY_FILTER_TYPE.to_string())
                    .or_insert_with(|| serde_json::Value::from(DEFAULT_BANDPASS_FILTER_TYPE));
            }
            crate::audio_engine_bridge::FilterResponseFamily::Notch => {
                params
                    .entry(KEY_FILTER_TYPE.to_string())
                    .or_insert_with(|| serde_json::Value::from(DEFAULT_NOTCH_FILTER_TYPE));
            }
            _ => {}
        }
    }

    pub(super) fn promote_inline_resample_aux_input(
        &mut self,
        fx_id: &str,
        port_name: &str,
        src_id: &str,
    ) -> String {
        const RESAMPLE_NODE_PREFIX: &str = "resample_";
        if !src_id.starts_with(RESAMPLE_NODE_PREFIX) {
            return src_id.to_string();
        }
        let Some(mut node_cfg) = self.nodes.remove(src_id) else {
            return src_id.to_string();
        };
        let base_id = alloc::format!("{fx_id}_{port_name}");
        let stage_aux_id = if self.nodes.contains_key(&base_id) {
            let unique_id = alloc::format!("{base_id}_{}", self.inline_counter);
            self.inline_counter += 1;
            unique_id
        } else {
            base_id
        };
        node_cfg.id.clone_from(&stage_aux_id);
        self.nodes.insert(stage_aux_id.clone(), node_cfg);
        for conn in &mut self.connections {
            if conn.source_id == src_id {
                conn.source_id.clone_from(&stage_aux_id);
            }
            if conn.target_id == src_id {
                conn.target_id.clone_from(&stage_aux_id);
            }
        }
        if self.explicitly_routed_sources.remove(src_id) {
            self.explicitly_routed_sources.insert(stage_aux_id.clone());
        }
        self.retarget_events(src_id, &stage_aux_id);
        stage_aux_id
    }

    pub(crate) fn schedule_video_scene_morph_ramp(
        &mut self,
        tgt: &str,
        spec: crate::evaluator::events_scheduling::AutomationCurve<'_>,
        start_offset: f64,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        const ZERO_BEAT: f64 = 0.0;
        const FULL_MIX: f64 = 1.0;

        let from_scene = spec.from;
        let to_scene = spec.to;
        let duration_beats = spec.duration_beats;
        let curve = spec.curve;
        if start_offset == ZERO_BEAT
            && let Some(node) = self.nodes.get_mut(tgt)
        {
            node.params
                .insert("palette".to_string(), serde_json::Value::from(from_scene));
            node.params.insert(
                "target_scene".to_string(),
                serde_json::Value::from(to_scene),
            );
        }
        events_scheduling::schedule_automation(
            tgt,
            "palette",
            crate::evaluator::events_scheduling::AutomationCurve {
                from: from_scene,
                to: from_scene,
                duration_beats,
                curve: super::METHOD_STEP,
            },
            start_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        events_scheduling::schedule_automation(
            tgt,
            "target_scene",
            crate::evaluator::events_scheduling::AutomationCurve {
                from: to_scene,
                to: to_scene,
                duration_beats,
                curve: super::METHOD_STEP,
            },
            start_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        if let Some(trans_expr) = named_args.and_then(|n| {
            n.get("transition")
                .or_else(|| n.get("transition_mode"))
                .or_else(|| n.get("morph_style"))
                .or_else(|| n.get("style"))
                .or_else(|| n.get("mode"))
        }) {
            let v = self.eval_expression(trans_expr, env);
            let mode_val = match v {
                RuntimeValue::Str(ref s) => {
                    crate::audio_engine_bridge::resolve_video_out_tag_value("transition_mode", s)
                        .map_or(ZERO_BEAT, |(_, num)| f64::from(num))
                }
                _ => v.as_f64(),
            };
            if start_offset == ZERO_BEAT
                && let Some(node) = self.nodes.get_mut(tgt)
            {
                node.params.insert(
                    "transition_mode".to_string(),
                    serde_json::Value::from(mode_val),
                );
            }
            events_scheduling::schedule_automation(
                tgt,
                "transition_mode",
                crate::evaluator::events_scheduling::AutomationCurve {
                    from: mode_val,
                    to: mode_val,
                    duration_beats,
                    curve: super::METHOD_STEP,
                },
                start_offset,
                &mut self.events,
                &mut self.current_loop_duration,
            );
        }
        events_scheduling::schedule_automation(
            tgt,
            "scene_mix",
            crate::evaluator::events_scheduling::AutomationCurve {
                from: ZERO_BEAT,
                to: FULL_MIX,
                duration_beats,
                curve,
            },
            start_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::NodeRef(tgt.to_string())
    }
}
