//! Keyed sidechain ducking (`.duck(...)` / `.sidechain(...)`) lowering for `Tona`.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        Evaluator,
        constants::{DEFAULT_VELOCITY, PARAM_GAIN},
        events_scheduling,
        values::{Environment, RuntimeValue},
    },
    types::{
        AudioConnection, AudioNodeConfig, Expression,
        constants::{MODULE_COMPRESSOR, NODE_OUT},
    },
};

const MIN_DUCK_AMOUNT: f64 = 0.05;
const MAX_DUCK_AMOUNT: f64 = 1.0;
const DUCK_BASE_THRESH_DB: f64 = -8.0;
const DUCK_THRESH_DB_SCALE: f64 = 20.0;
const DUCK_BASE_RATIO: f64 = 2.0;
const DUCK_RATIO_SCALE: f64 = 8.0;
const DUCK_DEFAULT_RELEASE_SECS: f64 = 0.080;
const DUCK_MIN_RELEASE_SECS: f64 = 0.010;
const DUCK_MAX_RELEASE_SECS: f64 = 2.0;
const DUCK_DEFAULT_ATTACK_SECS: f64 = 0.0035;
const DUCK_MIN_ATTACK_SECS: f64 = 0.0002;
const DUCK_MAX_ATTACK_SECS: f64 = 0.5;
const DUCK_DEFAULT_LOOKAHEAD_SECS: f64 = 0.0025;
const DUCK_MAX_LOOKAHEAD_SECS: f64 = 0.020;
const DUCK_DEFAULT_KNEE_DB: f64 = 6.0;
const DUCK_MAX_KNEE_DB: f64 = 24.0;
const DUCK_DEFAULT_DETECTION_MODE: f64 = 0.35;
const DUCK_DEFAULT_RMS_WINDOW_SECS: f64 = 0.008;
const DUCK_MIN_RMS_WINDOW_SECS: f64 = 0.001;
const DUCK_MAX_RMS_WINDOW_SECS: f64 = 0.100;
const DUCK_MAX_RANGE_DB_SCALE: f64 = 15.0;
const DUCK_MAX_RANGE_DB: f64 = 60.0;
const ZERO_MAKEUP_DB: f64 = 0.0;

impl Evaluator {
    pub(super) fn eval_duck_or_sidechain_method(
        &mut self,
        target_id: String,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let mut duck_targets = Vec::new();
        let mut numeric_arg = None;
        for arg in args {
            match self.eval_expression(arg, env) {
                RuntimeValue::NodeRef(id) => duck_targets.push(id),
                RuntimeValue::Number(n) if numeric_arg.is_none() => numeric_arg = Some(n),
                _ => {}
            }
        }
        let depth = if let Some(named_depth) = named_args.and_then(|n| {
            n.get("amount")
                .or_else(|| n.get("depth"))
                .or_else(|| n.get(PARAM_GAIN))
        }) {
            self.eval_expression(named_depth, env).as_f64()
        } else {
            numeric_arg.unwrap_or(DEFAULT_VELOCITY)
        };
        if duck_targets.is_empty() {
            events_scheduling::schedule_sidechain(
                &target_id,
                depth,
                self.current_loop_offset,
                &mut self.events,
            );
            return RuntimeValue::NodeRef(target_id);
        }

        let release_sec = named_args
            .and_then(|n| n.get("release").or_else(|| n.get("rel")))
            .map_or(DUCK_DEFAULT_RELEASE_SECS, |e| {
                self.eval_expression(e, env)
                    .as_f64()
                    .clamp(DUCK_MIN_RELEASE_SECS, DUCK_MAX_RELEASE_SECS)
            });
        let attack_sec = named_args
            .and_then(|n| n.get("attack").or_else(|| n.get("att")))
            .map_or(DUCK_DEFAULT_ATTACK_SECS, |e| {
                self.eval_expression(e, env)
                    .as_f64()
                    .clamp(DUCK_MIN_ATTACK_SECS, DUCK_MAX_ATTACK_SECS)
            });
        let lookahead_sec = named_args
            .and_then(|n| n.get("lookahead").or_else(|| n.get("lookahead_ms")))
            .map_or(DUCK_DEFAULT_LOOKAHEAD_SECS, |e| {
                self.eval_expression(e, env)
                    .as_f64()
                    .clamp(0.0, DUCK_MAX_LOOKAHEAD_SECS)
            });
        let knee_db = named_args
            .and_then(|n| n.get("knee"))
            .map_or(DUCK_DEFAULT_KNEE_DB, |e| {
                self.eval_expression(e, env)
                    .as_f64()
                    .clamp(0.0, DUCK_MAX_KNEE_DB)
            });
        let detection_mode = named_args
            .and_then(|n| n.get("detection_mode").or_else(|| n.get("det_mode")))
            .map_or(DUCK_DEFAULT_DETECTION_MODE, |e| {
                self.eval_expression(e, env).as_f64().clamp(0.0, 1.0)
            });
        let rms_window_sec = named_args.and_then(|n| n.get("rms_window_ms")).map_or(
            DUCK_DEFAULT_RMS_WINDOW_SECS,
            |e| {
                self.eval_expression(e, env)
                    .as_f64()
                    .clamp(DUCK_MIN_RMS_WINDOW_SECS, DUCK_MAX_RMS_WINDOW_SECS)
            },
        );

        let clamped_amt = depth.clamp(MIN_DUCK_AMOUNT, MAX_DUCK_AMOUNT);
        let range_db = named_args.and_then(|n| n.get("range")).map_or(
            DUCK_MAX_RANGE_DB_SCALE * clamped_amt,
            |e| {
                self.eval_expression(e, env)
                    .as_f64()
                    .abs()
                    .clamp(0.0, DUCK_MAX_RANGE_DB)
            },
        );
        let thresh_db = DUCK_BASE_THRESH_DB - DUCK_THRESH_DB_SCALE * clamped_amt;
        let ratio_val = DUCK_BASE_RATIO + DUCK_RATIO_SCALE * clamped_amt;
        let source_tail = self.find_owned_inline_tail(&target_id, env);

        for duck_target in duck_targets {
            let duck_tail = self.find_owned_inline_tail(&duck_target, env);
            let sc_id = format!("{duck_tail}_duck_{}", self.inline_counter);
            self.inline_counter += 1;

            let mut sc_params = HashMap::new();
            sc_params.insert("thresh".to_string(), serde_json::Value::from(thresh_db));
            sc_params.insert("ratio".to_string(), serde_json::Value::from(ratio_val));
            sc_params.insert("attack".to_string(), serde_json::Value::from(attack_sec));
            sc_params.insert("release".to_string(), serde_json::Value::from(release_sec));
            sc_params.insert(
                "makeup".to_string(),
                serde_json::Value::from(ZERO_MAKEUP_DB),
            );
            sc_params.insert("knee".to_string(), serde_json::Value::from(knee_db));
            sc_params.insert(
                "lookahead".to_string(),
                serde_json::Value::from(lookahead_sec),
            );
            sc_params.insert(
                "detection_mode".to_string(),
                serde_json::Value::from(detection_mode),
            );
            sc_params.insert(
                "rms_window_ms".to_string(),
                serde_json::Value::from(rms_window_sec),
            );
            sc_params.insert("range".to_string(), serde_json::Value::from(range_db));

            self.nodes.insert(
                sc_id.clone(),
                AudioNodeConfig {
                    id: sc_id.clone(),
                    module_type: MODULE_COMPRESSOR.to_string(),
                    params: sc_params,
                },
            );

            let mut redirected_any = false;
            for conn in &mut self.connections {
                if conn.source_id == duck_tail && !conn.is_modulation && conn.target_param.is_none()
                {
                    conn.source_id.clone_from(&sc_id);
                    redirected_any = true;
                }
            }
            if !redirected_any {
                self.connections
                    .push(AudioConnection::audio(&sc_id, NODE_OUT));
            }
            self.connections
                .push(AudioConnection::audio(&duck_tail, &sc_id));
            self.connections.push(AudioConnection {
                source_id: source_tail.clone(),
                source_port: None,
                target_id: sc_id,
                is_modulation: false,
                target_param: Some("sidechain".to_string()),
                mod_amount: None,
                mod_offset: None,
                mod_via: None,
            });
            self.explicitly_routed_sources.insert(duck_tail);
        }
        RuntimeValue::NodeRef(target_id)
    }
}
