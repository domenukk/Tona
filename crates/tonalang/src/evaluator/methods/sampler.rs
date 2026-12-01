//! Sampler chop configuration methods (`.slice`, `.chop`) for `Tona` (SPEC §7).
//!
//! These methods run on a sampler node receiver (`Sample("path").slice(4)`) and record
//! how many equal-length slices the loaded sample should be cut into. The concrete slice
//! boundaries — absolute sample frames — are only known once the audio file is decoded, so
//! the runtime emits the engine `SetSlices` message after loading the sample
//! (`runtime::AudioRuntime::load_graph`). Here we only stash the requested slice count on
//! the node config.

use alloc::string::{String, ToString};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        Evaluator,
        constants::{MODULE_SAMPLER, PARAM_SLICE_COUNT},
        routing_graph,
        values::{Environment, RuntimeValue},
    },
    types::{Expression, constants::MODULE_DRUM_RACK},
};

/// Default number of slices for `.chop()` / `.slice()` when no explicit count is given.
const DEFAULT_CHOP_SLICES: usize = 16;
/// Latest playback start (as a ratio of the sample length) a clip offset may move a sampler to.
const MAX_START_RATIO: f64 = 0.99;
const SECONDS_PER_MINUTE: f64 = 60.0;
const FALLBACK_BPM: f64 = 120.0;
const CLIP_SLICE_MODE_TIMES: &str = "times";
const PARAM_CLIP_SLICE_MODE: &str = "clip_slice_mode";
const PARAM_CLIP_SLICE_TIMES_SECS: &str = "clip_slice_times_secs";

#[must_use]
fn slice_expr_unit(expr: &Expression) -> Option<&str> {
    match expr {
        Expression::NumberLiteral { unit, .. } => unit.as_deref(),
        Expression::MemberAccess {
            object, property, ..
        } if matches!(object.as_ref(), Expression::NumberLiteral { .. }) => Some(property.as_str()),
        _ => None,
    }
}

#[must_use]
fn slice_runtime_unit(val: &RuntimeValue) -> Option<&str> {
    if let RuntimeValue::ParamLocked { params, .. } = val
        && let Some(RuntimeValue::Str(u)) =
            params.get(crate::evaluator::expressions::PARAM_TIME_UNIT_TAG)
    {
        return Some(u.as_str());
    }
    None
}

#[must_use]
fn resolve_slice_elem_unit<'a>(
    raw_elems: Option<&'a [Expression]>,
    idx: usize,
    val: &'a RuntimeValue,
) -> Option<&'a str> {
    raw_elems
        .and_then(|els| els.get(idx))
        .and_then(slice_expr_unit)
        .or_else(|| slice_runtime_unit(val))
}

#[must_use]
fn is_time_unit(unit: &str) -> bool {
    matches!(
        unit.to_ascii_lowercase().as_str(),
        "ms" | "s" | "sec" | "secs" | "second" | "seconds" | "beat" | "beats" | "bar" | "bars"
    )
}

#[must_use]
fn is_musical_beat_or_bar_unit(unit: &str) -> bool {
    matches!(
        unit.to_ascii_lowercase().as_str(),
        "beat" | "beats" | "bar" | "bars"
    )
}

fn resolve_drum_rack_pad_param_key(key: &str) -> Option<(u8, &'static str)> {
    let trimmed = key.trim();
    if let Some((raw_voice, raw_field)) = trimmed.split_once('.') {
        let voice = raw_voice
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase();
        let slot: u8 = match voice.as_str() {
            "kick" | "bd" => 0,
            "rim" | "rimshot" => 1,
            "snare" | "sd" => 2,
            "clap" | "cp" => 3,
            "tom_lo" | "tom_3" | "tom3" | "tom" => 4,
            "tom_mid" | "tom_2" | "tom2" => 5,
            "hat_c" | "hat_closed" | "closed_hat" | "hats" | "hat" | "ch" => 6,
            "tom_hi" | "tom_1" | "tom1" => 7,
            "shaker" => 8,
            "perc" | "percussion" => 9,
            "hat_o" | "hat_open" | "open_hat" | "oh" => 10,
            "conga_lo" => 11,
            "conga_hi" | "conga" => 12,
            "crash" => 13,
            "cowbell" | "cb" | "clave" => 14,
            "ride" => 15,
            _ => return None,
        };
        let norm_field = match raw_field.trim().to_ascii_lowercase().as_str() {
            "gain" | "vol" | "volume" | "level" => "gain",
            "pan" => "pan",
            "pitch" | "tune" | "transpose" => "pitch",
            "choke" | "choke_group" => "choke",
            _ => return None,
        };
        return Some((36 + slot, norm_field));
    }
    let rest = trimmed
        .strip_prefix("pad_")
        .or_else(|| trimmed.strip_prefix("pad"))?;
    let (idx_str, raw_field) = rest.split_once('_')?;
    let raw_idx = match idx_str.parse::<u8>() {
        Ok(idx) => idx,
        Err(err) => {
            tracing::trace!(index = %idx_str, error = %err, "Invalid pad index in slice_to_drum_rack");
            return None;
        }
    };
    let midi_note = if raw_idx < 16 {
        36 + raw_idx
    } else if raw_idx < 128 {
        raw_idx
    } else {
        return None;
    };
    let norm_field = match raw_field.trim().to_ascii_lowercase().as_str() {
        "gain" | "vol" | "volume" | "level" => "gain",
        "pan" => "pan",
        "pitch" | "tune" | "transpose" => "pitch",
        "choke" | "choke_group" => "choke",
        _ => return None,
    };
    Some((midi_note, norm_field))
}

impl Evaluator {
    /// The sampler node `target_id` plays through: `target_id` itself when it is a sampler
    /// (`MODULE_SAMPLER`), else the root generator of the effect chain it is the tail of
    /// (`brk = Sample("x").hpf(420.hz)` binds `brk` to the `HighPass` device).
    pub(crate) fn sampler_root_id(&self, target_id: &str) -> Option<String> {
        if self.is_sampler_node(target_id) {
            return Some(target_id.to_string());
        }
        let root_id = routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        self.is_sampler_node(&root_id).then_some(root_id)
    }

    /// True when `target_id` resolves to a sampler track (see [`Self::sampler_root_id`]). Shared
    /// by the slice-index playback path so a numeric pattern step (`brk.play [0 1 2 3]`) is read
    /// as a slice index rather than a drum velocity gate.
    pub(crate) fn is_sampler_target(&self, target_id: &str) -> bool {
        if self.is_sampler_node(target_id) {
            return true;
        }
        let root_id =
            routing_graph::find_root_generator_ref(target_id, &self.nodes, &self.connections);
        self.is_sampler_node(root_id)
    }

    /// True when the node `node_id` itself is a sampler or looper module.
    fn is_sampler_node(&self, node_id: &str) -> bool {
        self.nodes.get(node_id).is_some_and(|node| {
            let canonical =
                crate::audio_engine_bridge::resolve_canonical_module_cow(&node.module_type);
            canonical.as_ref() == MODULE_SAMPLER
                || canonical.as_ref() == audio_engine::modules::names::MODULE_LOOPER
                || canonical.as_ref() == audio_engine::modules::names::MODULE_LIVE_LOOPER
                || node.module_type.eq_ignore_ascii_case("Looper")
        })
    }

    /// Handles the sampler chop methods `.slice(n)`, `.chop(n)`, and `.slice_to_drum_rack(n)`
    /// on a sampler or drum rack node receiver.
    pub(crate) fn eval_sampler_methods(
        &mut self,
        method_lower: &str,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        if method_lower == "slice_to_drum_rack" {
            return Some(self.eval_slice_to_drum_rack(target_id, args, named_args, env));
        }
        if matches!(method_lower, "trim" | "window") {
            return self.eval_sampler_trim(target_id, args, named_args, env);
        }
        if matches!(
            method_lower,
            "clip" | "clip_slip" | "clip_fade" | "clip_gain" | "clip_mute"
        ) {
            return Some(self.eval_legacy_clip_method(method_lower, target_id));
        }
        if matches!(method_lower, "slice" | "chop") {
            return self.eval_sampler_slice_chop(target_id, args, named_args, env);
        }
        if matches!(method_lower, "reverse" | "rev") {
            return self.eval_sampler_reverse(target_id, args, named_args, env);
        }
        None
    }

    fn eval_sampler_reverse(
        &mut self,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let sampler_id = self.sampler_root_id(target_id)?;
        let is_rev = args
            .first()
            .or_else(|| named_args.and_then(|n| n.get("reverse").or_else(|| n.get("rev"))))
            .is_none_or(|e| match self.eval_expression(e, env) {
                RuntimeValue::Bool(b) => b,
                RuntimeValue::Number(n) => n.abs() > 1e-6,
                RuntimeValue::Str(s) => !matches!(
                    s.trim()
                        .trim_start_matches('#')
                        .to_ascii_lowercase()
                        .as_str(),
                    "false" | "off" | "0"
                ),
                _ => true,
            });
        if let Some(node) = self.nodes.get_mut(&sampler_id) {
            node.params.insert(
                "reverse".to_string(),
                serde_json::json!(if is_rev { 1.0 } else { 0.0 }),
            );
        }
        Some(RuntimeValue::NodeRef(target_id.to_string()))
    }

    fn eval_slice_to_drum_rack(
        &mut self,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let root_id = self
            .sampler_root_id(target_id)
            .unwrap_or_else(|| target_id.to_string());
        let count = args
            .first()
            .or_else(|| named_args.and_then(|n| n.get("slice_count").or_else(|| n.get("slices"))))
            .map_or(DEFAULT_CHOP_SLICES, |first| {
                let n = self.eval_expression(first, env).as_f64();
                if n >= 1.0 {
                    n.round() as usize
                } else {
                    DEFAULT_CHOP_SLICES
                }
            });
        let choke_group = named_args
            .and_then(|n| n.get("choke_group").or_else(|| n.get("choke")))
            .or_else(|| args.get(1))
            .map_or(1_u64, |expr| {
                let g = self.eval_expression(expr, env).as_f64();
                if g >= 0.0 { g.round() as u64 } else { 1 }
            });

        let mut pad_overrides: alloc::vec::Vec<(String, u8, &'static str, f64)> =
            alloc::vec::Vec::new();
        if let Some(n_map) = named_args {
            let mut sorted_keys: alloc::vec::Vec<&String> = n_map.keys().collect();
            sorted_keys.sort();
            for key in sorted_keys {
                if matches!(
                    key.trim().to_ascii_lowercase().as_str(),
                    "slice_count" | "slices" | "choke_group" | "choke"
                ) {
                    continue;
                }
                if let Some((midi_note, norm_field)) = resolve_drum_rack_pad_param_key(key)
                    && let Some(expr) = n_map.get(key)
                {
                    let mut evaluated = HashMap::new();
                    self.insert_evaluated_decl_param(
                        crate::types::constants::MODULE_DRUM_MACHINE,
                        &root_id,
                        key,
                        expr,
                        &mut evaluated,
                        env,
                    );
                    let raw_val = evaluated
                        .values()
                        .find_map(serde_json::Value::as_f64)
                        .unwrap_or_else(|| self.eval_expression(expr, env).as_f64());
                    pad_overrides.push((key.clone(), midi_note, norm_field, raw_val));
                }
            }
        }

        if let Some(node) = self.nodes.get_mut(&root_id) {
            node.module_type = MODULE_DRUM_RACK.to_string();
            node.params
                .insert(PARAM_SLICE_COUNT.to_string(), serde_json::json!(count));
            node.params
                .insert("choke_group".to_string(), serde_json::json!(choke_group));
            for (raw_key, midi_note, norm_field, raw_val) in &pad_overrides {
                let clamped = match *norm_field {
                    "gain" => raw_val.clamp(0.0, 2.0),
                    "pan" => raw_val.clamp(-1.0, 1.0),
                    "pitch" => raw_val.clamp(-24.0, 24.0),
                    "choke" => raw_val.round().clamp(0.0, 15.0),
                    _ => *raw_val,
                };
                node.params
                    .insert(raw_key.clone(), serde_json::json!(clamped));
                node.params.insert(
                    alloc::format!("pad_{midi_note}_{norm_field}"),
                    serde_json::json!(clamped),
                );
            }
        }

        for (_raw_key, midi_note, norm_field, raw_val) in pad_overrides {
            if !matches!(norm_field, "gain" | "pan") {
                continue;
            }
            let clamped = if norm_field == "gain" {
                raw_val.clamp(0.0, 2.0)
            } else {
                raw_val.clamp(-1.0, 1.0)
            };
            let mut target_midis = alloc::vec![midi_note];
            if (36..48).contains(&midi_note) {
                target_midis.push(midi_note - 12);
            }
            for target_midi in target_midis {
                let mut ev_params = HashMap::new();
                ev_params.insert(
                    crate::types::constants::PARAM_PARAMETER.to_string(),
                    serde_json::Value::String(alloc::format!("pad_{target_midi}_{norm_field}")),
                );
                ev_params.insert(
                    crate::types::constants::PARAM_FROM.to_string(),
                    serde_json::json!(clamped),
                );
                ev_params.insert(
                    crate::types::constants::PARAM_TO.to_string(),
                    serde_json::json!(clamped),
                );
                ev_params.insert(
                    crate::types::constants::PARAM_START_BEAT.to_string(),
                    serde_json::json!(0.0),
                );
                ev_params.insert(
                    crate::types::constants::PARAM_END_BEAT.to_string(),
                    serde_json::json!(0.0),
                );
                ev_params.insert(
                    crate::types::constants::PARAM_CURVE.to_string(),
                    serde_json::Value::String(crate::types::constants::CURVE_STEP.to_string()),
                );
                ev_params.insert(
                    crate::evaluator::PARAM_TRANSITION_AUX.to_string(),
                    serde_json::Value::Bool(true),
                );
                self.events.push(crate::types::ScheduledEvent {
                    time_in_beats: 0.0,
                    target_id: root_id.clone(),
                    event_type: crate::types::constants::EVENT_AUTOMATE.to_string(),
                    params: ev_params,
                    source_spans: alloc::vec::Vec::new(),
                });
            }
        }

        RuntimeValue::NodeRef(target_id.to_string())
    }

    fn eval_sampler_trim(
        &mut self,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let sampler_id = self.sampler_root_id(target_id)?;
        let start_val = args
            .first()
            .or_else(|| {
                named_args.and_then(|n| {
                    n.get("start")
                        .or_else(|| n.get("from"))
                        .or_else(|| n.get("start_ratio"))
                })
            })
            .map_or(0.0, |e| self.eval_expression(e, env).as_f64())
            .clamp(0.0, MAX_START_RATIO);
        let end_val = args
            .get(1)
            .or_else(|| {
                named_args.and_then(|n| {
                    n.get("end")
                        .or_else(|| n.get("to"))
                        .or_else(|| n.get("end_ratio"))
                })
            })
            .map_or(1.0, |e| self.eval_expression(e, env).as_f64())
            .clamp(start_val + 0.01, 1.0);
        if let Some(node) = self.nodes.get_mut(&sampler_id) {
            node.params
                .insert("start".to_string(), serde_json::json!(start_val));
            node.params
                .insert("start_ratio".to_string(), serde_json::json!(start_val));
            node.params
                .insert("end".to_string(), serde_json::json!(end_val));
            node.params
                .insert("end_ratio".to_string(), serde_json::json!(end_val));
        }
        Some(RuntimeValue::NodeRef(target_id.to_string()))
    }

    /// Emits a `DiagnosticCode::RemovedSpelling` error for legacy imperative `.clip*` calls
    /// and returns the node reference without scheduling fake notes or muting tracks.
    fn eval_legacy_clip_method(&mut self, method_lower: &str, target_id: &str) -> RuntimeValue {
        let line = self.current_call_loc.line.max(1);
        let col = self.current_call_loc.column.max(1);
        if !self.diagnostics.iter().any(|d| {
            d.line == line
                && d.column == col
                && d.code == Some(crate::types::DiagnosticCode::RemovedSpelling)
        }) {
            let mut diag = crate::types::Diagnostic::new(
                alloc::format!(
                    "RemovedSpelling: '.{method_lower}()' on '{target_id}' is removed per SPEC.md Appendix B; arrange clips inside 'song {{ }}' blocks instead."
                ),
                line,
                col,
                crate::types::constants::SEVERITY_ERROR,
            )
            .with_code(crate::types::DiagnosticCode::RemovedSpelling);
            diag.suggestion = Some("song { }".into());
            diag.help = Some("use 'song { ... }' for arrangement clips".into());
            self.diagnostics.push(diag);
        }
        RuntimeValue::NodeRef(target_id.to_string())
    }

    fn eval_sampler_slice_chop(
        &mut self,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let sampler_id = self.sampler_root_id(target_id)?;
        let first_expr = args.first().or_else(|| {
            named_args.and_then(|n| {
                n.get("slice_count")
                    .or_else(|| n.get("slices"))
                    .or_else(|| n.get("count"))
                    .or_else(|| n.get("mode"))
            })
        });
        let first_val = first_expr.map(|first| self.eval_expression(first, env));

        let mut slice_count = DEFAULT_CHOP_SLICES;
        match first_val {
            Some(RuntimeValue::Str(ref s))
                if matches!(
                    s.trim()
                        .trim_start_matches('#')
                        .to_ascii_lowercase()
                        .as_str(),
                    "transients" | "transient"
                ) =>
            {
                let sensitivity = named_args
                    .and_then(|n| n.get("sensitivity").or_else(|| n.get("thresh")))
                    .or_else(|| args.get(1))
                    .map_or(0.5_f32, |e| {
                        (self.eval_expression(e, env).as_f64() as f32).clamp(0.0, 1.0)
                    });
                self.configure_sample_slice(
                    &sampler_id,
                    crate::evaluator::audio_tracks::SliceSpec::Transients { sensitivity },
                );
            }
            Some(RuntimeValue::Array(ref arr)) => {
                let raw_elems = match first_expr {
                    Some(Expression::ArrayLiteral { elements, .. }) => Some(elements.as_slice()),
                    _ => None,
                };
                let has_time_units = arr
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, val)| resolve_slice_elem_unit(raw_elems, idx, val))
                    .any(is_time_unit);
                if has_time_units {
                    let safe_bpm = if self.bpm > 0.0 {
                        self.bpm
                    } else {
                        FALLBACK_BPM
                    };
                    let beat_secs = SECONDS_PER_MINUTE / safe_bpm;
                    let mut times_secs = alloc::vec::Vec::with_capacity(arr.len());
                    for (idx, val) in arr.iter().enumerate() {
                        let raw_num = val.as_f64();
                        let is_musical = resolve_slice_elem_unit(raw_elems, idx, val)
                            .is_some_and(is_musical_beat_or_bar_unit);
                        let secs = if is_musical {
                            raw_num * beat_secs
                        } else {
                            raw_num
                        };
                        if secs.is_finite() && secs >= 0.0 {
                            times_secs.push(secs);
                        }
                    }
                    slice_count = times_secs.len().max(1);
                    if let Some(node) = self.nodes.get_mut(&sampler_id) {
                        node.params.insert(
                            PARAM_CLIP_SLICE_MODE.to_string(),
                            serde_json::Value::String(CLIP_SLICE_MODE_TIMES.to_string()),
                        );
                        node.params.insert(
                            PARAM_CLIP_SLICE_TIMES_SECS.to_string(),
                            serde_json::json!(times_secs),
                        );
                        node.params.insert(
                            PARAM_SLICE_COUNT.to_string(),
                            serde_json::json!(slice_count),
                        );
                    }
                } else {
                    let ratios: alloc::vec::Vec<f64> =
                        arr.iter().map(RuntimeValue::as_f64).collect();
                    slice_count = ratios.len().max(1);
                    self.configure_sample_slice(
                        &sampler_id,
                        crate::evaluator::audio_tracks::SliceSpec::Explicit(ratios),
                    );
                }
            }
            Some(ref v) => {
                let n = v.as_f64();
                if n >= 1.0 {
                    slice_count = n.round() as usize;
                }
                self.configure_sample_slice(
                    &sampler_id,
                    crate::evaluator::audio_tracks::SliceSpec::Count(slice_count),
                );
            }
            None => {
                self.configure_sample_slice(
                    &sampler_id,
                    crate::evaluator::audio_tracks::SliceSpec::Count(slice_count),
                );
            }
        }

        let start_opt = named_args
            .and_then(|n| {
                n.get("start")
                    .or_else(|| n.get("from"))
                    .or_else(|| n.get("start_ratio"))
            })
            .map(|e| {
                self.eval_expression(e, env)
                    .as_f64()
                    .clamp(0.0, MAX_START_RATIO)
            });
        let end_opt = named_args
            .and_then(|n| {
                n.get("end")
                    .or_else(|| n.get("to"))
                    .or_else(|| n.get("end_ratio"))
            })
            .map(|e| self.eval_expression(e, env).as_f64().clamp(0.01, 1.0));
        let pitch_opt = named_args
            .and_then(|n| {
                n.get("pitch")
                    .or_else(|| n.get("transpose"))
                    .or_else(|| n.get("pitch_shift"))
            })
            .map(|e| self.eval_expression(e, env).as_f64());
        let choke_opt = named_args
            .and_then(|n| n.get("choke").or_else(|| n.get("choke_group")))
            .map(|e| self.eval_expression(e, env).as_bool());

        if let Some(node) = self.nodes.get_mut(&sampler_id) {
            node.params
                .entry(PARAM_SLICE_COUNT.to_string())
                .or_insert_with(|| serde_json::json!(slice_count));
            if let Some(choke) = choke_opt {
                node.params
                    .insert("clip_choke".to_string(), serde_json::json!(choke));
                node.params.insert(
                    "choke_group".to_string(),
                    serde_json::json!(i32::from(choke)),
                );
            }
            if let Some(s) = start_opt {
                node.params
                    .insert("start".to_string(), serde_json::json!(s));
                node.params
                    .insert("start_ratio".to_string(), serde_json::json!(s));
            }
            if let Some(e) = end_opt {
                let min_end = start_opt.unwrap_or(0.0) + 0.01;
                let clamped_end = e.clamp(min_end.min(1.0), 1.0);
                node.params
                    .insert("end".to_string(), serde_json::json!(clamped_end));
                node.params
                    .insert("end_ratio".to_string(), serde_json::json!(clamped_end));
            }
            if let Some(p) = pitch_opt {
                node.params
                    .insert("pitch".to_string(), serde_json::json!(p));
            }
        }
        Some(RuntimeValue::NodeRef(target_id.to_string()))
    }
}
