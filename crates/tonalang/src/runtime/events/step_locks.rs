//! Per-step parameter lock port resolution, spawn-time baseline capture, and release restoration.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::{
    graph::{DataValue, GraphNode, NodeId, PortDefinition},
    modules::drum_machine::DrumMachineNode,
};
use hashbrown::HashMap;

use super::super::AudioRuntime;
use crate::{
    audio_engine_bridge::{
        create_audio_module, resolve_canonical_module, resolve_named_input_port,
        translate_drum_params_from_config, wiring_and_params::scale_scalar_engine_parameter,
    },
    evaluator::AUTO_FILTER_SUFFIX,
    types::constants::{
        MODULE_DRUM_MACHINE, MODULE_LADDER_FILTER, MODULE_POLY_SYNTH, MODULE_SAMPLER, MODULE_SYNTH,
        PARAM_ATTACK, PARAM_CUTOFF, PARAM_DECAY, PARAM_DRIVE, PARAM_FILTER_ENV_AMOUNT, PARAM_GAIN,
        PARAM_GLIDE, PARAM_PAN, PARAM_PITCH, PARAM_PITCH_SHIFT, PARAM_RELEASE, PARAM_RES,
        PARAM_RESONANCE, PARAM_SAMPLE_OFFSET, PARAM_SUSTAIN, PARAM_TONE, PARAM_TRANSPOSE,
    },
};

/// Semitones per octave for `2^(st / 12)` frequency-multiplier conversion.
const SEMITONES_PER_OCTAVE_F32: f32 = 12.0;
/// Minimum positive pitch ratio for `PolySynth.pitch`.
const MIN_POLY_PITCH_RATIO: f32 = 0.0001;

/// Engine port a `Synth` cutoff lock zeroes so the lock is not swept by the filter envelope.
const PORT_SYNTH_ENV_MOD: &str = "env_mod";
/// Engine port a `Sampler` pitch lock offsets (semitones).
pub const PORT_SAMPLER_PITCH_OFFSET: &str = "pitch_offset";
/// Engine port a `Sampler` / `Audio` clip `from:` / `sample_offset` lock drives (`[0.0, 1.0]`).
pub const PORT_SAMPLER_SAMPLE_START: &str = "sample_start";
/// Engine port a `Sampler` / `Audio` clip `warp:` mode lock drives (`0.0..=1.0`).
pub const PORT_SAMPLER_TIME_STRETCH: &str = "time_stretch";
/// Engine port a `Sampler` / `Audio` clip `bpm:` / `stretch_ratio` playback-rate lock drives.
pub const PORT_SAMPLER_WARP_SPEED: &str = "warp_speed";

/// Per-step lockable parameters (`cutoff: [..]`, `decay: [..]`, `gain: [..]`, ... on a pattern step).
const STEP_LOCK_PARAMS: &[&str] = &[
    PARAM_CUTOFF,
    PARAM_RESONANCE,
    PARAM_DRIVE,
    PARAM_DECAY,
    PARAM_ATTACK,
    PARAM_SUSTAIN,
    PARAM_RELEASE,
    PARAM_GAIN,
    PARAM_PITCH,
    PARAM_PITCH_SHIFT,
    PARAM_TONE,
    PARAM_SAMPLE_OFFSET,
    PARAM_FILTER_ENV_AMOUNT,
    PARAM_GLIDE,
];

/// Engine parameters a step lock writes verbatim besides the [`STEP_LOCK_PARAMS`] ports.
const STEP_LOCK_DERIVED_PORTS: &[&str] = &[
    PARAM_PAN,
    PORT_SYNTH_ENV_MOD,
    PORT_SAMPLER_PITCH_OFFSET,
    PORT_SAMPLER_SAMPLE_START,
    PORT_SAMPLER_TIME_STRETCH,
    PORT_SAMPLER_WARP_SPEED,
];

/// Why a per-step lock cannot take effect as written; each is reported once per node and name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepLockIssue {
    /// The module has no port for the lock key, and no auto-filter takes it instead.
    NoPort,
    /// The locked port has no baseline, so a later unlocked step cannot restore it.
    NoBaseline,
}

impl StepLockIssue {
    /// What happens to the lock, completing "step lock `name` on `target` ...".
    #[must_use]
    const fn consequence(self) -> &'static str {
        match self {
            Self::NoPort => "is ignored: the module has no port for it",
            Self::NoBaseline => "has no baseline, so it stays at the locked value",
        }
    }
}

#[derive(Clone, Copy)]
struct FilterStepLockTarget<'a> {
    node_id: NodeId,
    canonical: &'a str,
    is_auto_filter: bool,
}

#[derive(Clone, Copy)]
struct StepLockApplyCtx<'a> {
    target_id: &'a str,
    node_id: NodeId,
    canonical: &'a str,
    midi_num: u8,
    filter: Option<FilterStepLockTarget<'a>>,
}

/// Engine port `lock_key` drives on a node, preferring ports the node reports a value for.
fn step_lock_port_of(
    canonical: &str,
    inputs: &[PortDefinition],
    node: &dyn GraphNode,
    lock_key: &str,
) -> Option<String> {
    let reports_value =
        |port: &str| matches!(node.get_parameter(port), Some(DataValue::Control(_)));
    match resolve_named_input_port(canonical, inputs, lock_key) {
        Some(input_port) if reports_value(&input_port) => Some(input_port),
        _ if reports_value(lock_key) => Some(lock_key.to_string()),
        unreported_input_port => unreported_input_port,
    }
}

#[must_use]
fn parse_drum_pad_port_index(param_name: &str) -> Option<usize> {
    const DECIMAL_RADIX: usize = 10;
    let rest = param_name.strip_prefix("pad")?;
    let (digits, _) = rest.split_once('_')?;
    if digits.is_empty() {
        return None;
    }
    let mut idx = 0_usize;
    for byte in digits.bytes() {
        if !byte.is_ascii_digit() {
            return None;
        }
        idx = idx
            .checked_mul(DECIMAL_RADIX)?
            .checked_add(usize::from(byte - b'0'))?;
    }
    Some(idx)
}

impl AudioRuntime {
    /// Resolves, once per spawned node, the engine port each step-lock key drives and captures
    /// the node's real spawn-time value of those ports and of [`STEP_LOCK_DERIVED_PORTS`].
    pub(crate) fn seed_node_parameter_baselines(
        &mut self,
        node_id: NodeId,
        module_type: &str,
        node: &dyn GraphNode,
    ) {
        let canonical = resolve_canonical_module(module_type);
        let definition = node.definition();
        for &lock_key in STEP_LOCK_PARAMS {
            if let Some(port) = step_lock_port_of(&canonical, &definition.inputs, node, lock_key) {
                self.capture_spawn_baseline(node_id, node, &port);
                self.step_lock_ports.insert((node_id, lock_key), port);
            }
        }
        for &port in STEP_LOCK_DERIVED_PORTS {
            self.capture_spawn_baseline(node_id, node, port);
        }
    }

    /// Records `node`'s spawn-time value of `port` as its step-lock baseline when it reports one.
    fn capture_spawn_baseline(&mut self, node_id: NodeId, node: &dyn GraphNode, port: &str) {
        if let Some(DataValue::Control(spawn_value)) = node.get_parameter(port) {
            self.locked_param_baselines
                .entry((node_id, port.to_string()))
                .or_insert(spawn_value);
        }
    }

    /// Applies per-step parameter locks and restores parameters released on this step.
    pub(crate) fn apply_step_parameter_locks(
        &mut self,
        target_id: &str,
        node_id: NodeId,
        canonical: &str,
        midi_num: u8,
        params: &HashMap<String, serde_json::Value>,
    ) {
        if self.active_step_locks.is_empty()
            && !params.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "note" | "notes" | "duration_beats" | "velocity" | "source"
                )
            })
        {
            return;
        }
        let filter_target = self.resolve_step_lock_filter_target(target_id, node_id, canonical);
        let filter_node_id = filter_target.as_ref().map(|&(fid, _, _)| fid);
        let filter_ctx =
            filter_target
                .as_ref()
                .map(|(fid, fcanon, is_auto)| FilterStepLockTarget {
                    node_id: *fid,
                    canonical: fcanon.as_str(),
                    is_auto_filter: *is_auto,
                });
        let apply_ctx = StepLockApplyCtx {
            target_id,
            node_id,
            canonical,
            midi_num,
            filter: filter_ctx,
        };

        let mut step_updates: Vec<(NodeId, String, f32)> = Vec::new();

        for &lock_key in STEP_LOCK_PARAMS {
            let Some(val_f64) = params.get(lock_key).and_then(|v| {
                v.as_f64().or_else(|| {
                    (lock_key == PARAM_PITCH || lock_key == PARAM_PITCH_SHIFT)
                        .then(|| {
                            v.as_str()
                                .and_then(crate::evaluator::audio_tracks::parse_pitch_semitones)
                        })
                        .flatten()
                })
            }) else {
                continue;
            };
            let effective_key = if lock_key == PARAM_PITCH_SHIFT {
                PARAM_PITCH
            } else {
                lock_key
            };
            self.apply_single_step_lock_key(
                apply_ctx,
                effective_key,
                val_f64 as f32,
                params,
                &mut step_updates,
            );
        }

        if canonical == MODULE_SAMPLER {
            const MIN_WARP_SPEED: f32 = 0.1;
            const MAX_WARP_SPEED: f32 = 4.0;
            const UNITY_RATE_EPS: f64 = 1.0e-4;
            const PITCH_SHIFT_EPS: f64 = 1.0e-4;
            let warp_mode = params
                .get("warp")
                .and_then(serde_json::Value::as_str)
                .map(crate::evaluator::audio_tracks::WarpMode::parse);
            let clip_rate = params
                .get("playback_rate")
                .and_then(serde_json::Value::as_f64)
                .or_else(|| {
                    params
                        .get("stretch_ratio")
                        .and_then(serde_json::Value::as_f64)
                        .filter(|&r| r > UNITY_RATE_EPS)
                        .map(|r| 1.0 / r)
                })
                .or_else(|| {
                    params
                        .get("bpm")
                        .and_then(serde_json::Value::as_f64)
                        .filter(|&b| b > 1.0)
                        .map(|b| self.bpm.max(1.0) / b)
                });
            let has_pitch_shift = params
                .get(PARAM_PITCH)
                .or_else(|| params.get(PARAM_PITCH_SHIFT))
                .and_then(|v| {
                    v.as_f64().or_else(|| {
                        v.as_str()
                            .and_then(crate::evaluator::audio_tracks::parse_pitch_semitones)
                    })
                })
                .is_some_and(|st| st.is_finite() && st.abs() > PITCH_SHIFT_EPS);
            if let Some(mode) = warp_mode {
                let active_rate = clip_rate.filter(|&r| r.is_finite() && r > UNITY_RATE_EPS);
                if mode == crate::evaluator::audio_tracks::WarpMode::Off {
                    step_updates.push((node_id, PORT_SAMPLER_TIME_STRETCH.to_string(), 0.0));
                    step_updates.push((node_id, PORT_SAMPLER_WARP_SPEED.to_string(), 1.0));
                } else if let Some(rate) = active_rate {
                    let needs_stretch = (rate - 1.0).abs() > UNITY_RATE_EPS || has_pitch_shift;
                    let ts_param = if needs_stretch {
                        mode.sampler_time_stretch_param()
                    } else {
                        0.0
                    };
                    step_updates.push((node_id, PORT_SAMPLER_TIME_STRETCH.to_string(), ts_param));
                    step_updates.push((
                        node_id,
                        PORT_SAMPLER_WARP_SPEED.to_string(),
                        (rate as f32).clamp(MIN_WARP_SPEED, MAX_WARP_SPEED),
                    ));
                } else if has_pitch_shift {
                    step_updates.push((
                        node_id,
                        PORT_SAMPLER_TIME_STRETCH.to_string(),
                        mode.sampler_time_stretch_param(),
                    ));
                    step_updates.push((node_id, PORT_SAMPLER_WARP_SPEED.to_string(), 1.0));
                }
            }
        }

        let clip_dur_secs = params
            .get("sample")
            .and_then(serde_json::Value::as_str)
            .and_then(|s| self.lookup_sampler_clip_zone_slot(node_id, s))
            .map(|slot| slot.duration_secs)
            .or_else(|| self.sampler_clip_meta.get(node_id).map(|m| m.duration_secs));
        // Multi-clip preloaded zones receive their per-voice `from:` offset via `CC_SAMPLE_START_OFFSET`
        // in `dispatch_note_on_event`; only fall back to node-level `sample_start` for non-zone single clips.
        let uses_preloaded_zone = params
            .get("sample")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|s| self.lookup_sampler_clip_zone_slot(node_id, s).is_some());
        if canonical == MODULE_SAMPLER
            && !uses_preloaded_zone
            && params.contains_key("sample")
            && !params.contains_key("slice_index")
            && !params.contains_key(PARAM_SAMPLE_OFFSET)
            && let Some(offset_beats) = params.get("offset").and_then(serde_json::Value::as_f64)
            && offset_beats > 0.0
            && let Some(duration_secs) = clip_dur_secs
            && duration_secs > 1.0e-6
        {
            const SECONDS_PER_MINUTE: f64 = 60.0;
            let playback_rate = params
                .get("playback_rate")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0);
            let offset_secs =
                offset_beats * (SECONDS_PER_MINUTE / self.bpm.max(1.0)) * playback_rate;
            let norm_start = (offset_secs / duration_secs).clamp(0.0, 1.0) as f32;
            self.apply_single_step_lock_key(
                apply_ctx,
                PARAM_SAMPLE_OFFSET,
                norm_start,
                params,
                &mut step_updates,
            );
        }

        let pad_scope = (canonical == MODULE_DRUM_MACHINE)
            .then(|| DrumMachineNode::pad_for_note(midi_num))
            .flatten();

        if let Some(pan_val) = params.get(PARAM_PAN).and_then(serde_json::Value::as_f64) {
            let clamped_pan = (pan_val as f32).clamp(-1.0, 1.0);
            if let Some(pad_idx) = pad_scope {
                step_updates.push((node_id, format!("pad{pad_idx}_pan"), clamped_pan));
            } else {
                step_updates.push((node_id, PARAM_PAN.to_string(), clamped_pan));
            }
        }

        self.record_step_lock_baselines(target_id, canonical, &step_updates);
        let restores =
            self.take_released_step_locks(node_id, filter_node_id, pad_scope, &step_updates);

        for (r_node, r_param, r_val) in restores {
            self.send_param_update_with_mod_maps(
                r_node,
                r_param,
                r_val,
                "process_block:StepLockRestore",
            );
        }

        for (u_node, u_param, u_val) in step_updates {
            self.active_step_locks.insert((u_node, u_param.clone()));
            self.send_param_update_with_mod_maps(
                u_node,
                u_param,
                u_val,
                "process_block:StepLockUpdate",
            );
        }
    }

    #[must_use]
    fn resolve_step_lock_filter_target(
        &self,
        target_id: &str,
        node_id: NodeId,
        canonical: &str,
    ) -> Option<(NodeId, String, bool)> {
        const MAX_INLINE_FILTER_HOPS: usize = 16;
        let auto_filter_id = format!("{target_id}{AUTO_FILTER_SUFFIX}");
        if let Some(&af_nid) = self.name_to_node_id.get(&auto_filter_id) {
            return Some((af_nid, MODULE_LADDER_FILTER.to_string(), true));
        }
        let may_route_to_inline = canonical == MODULE_SAMPLER
            || self.step_lock_ports.get(&(node_id, PARAM_CUTOFF)).is_none()
            || self.step_lock_ports.get(&(node_id, PARAM_DRIVE)).is_none();
        if !may_route_to_inline {
            return None;
        }
        let graph = self.current_graph.as_ref()?;
        let mut cur = target_id;
        let mut fallback: Option<(NodeId, String, bool)> = None;
        for _ in 0..MAX_INLINE_FILTER_HOPS {
            let Some(conn) = graph.connections.iter().find(|c| {
                c.source_id == cur
                    && !c.is_modulation
                    && c.target_param.is_none()
                    && !crate::types::constants::is_terminal_node(&c.target_id)
            }) else {
                break;
            };
            cur = conn.target_id.as_str();
            if let Some(cfg) = graph.nodes.get(cur) {
                let stage_canon = resolve_canonical_module(&cfg.module_type);
                if crate::audio_engine_bridge::instrument_params::is_filter_topology_module(
                    &stage_canon,
                ) && let Some(&stage_nid) = self.name_to_node_id.get(cur)
                {
                    if stage_canon != crate::types::constants::MODULE_HIGH_PASS {
                        return Some((stage_nid, stage_canon, false));
                    }
                    if fallback.is_none() {
                        fallback = Some((stage_nid, stage_canon, false));
                    }
                }
            }
        }
        fallback
    }

    fn push_filter_step_lock_updates(
        &mut self,
        ctx: StepLockApplyCtx<'_>,
        effective_key: &'static str,
        val: f32,
        params: &HashMap<String, serde_json::Value>,
        step_updates: &mut Vec<(NodeId, String, f32)>,
    ) {
        const ZERO_F32: f32 = 0.0;

        let StepLockApplyCtx {
            target_id,
            node_id,
            canonical,
            filter,
            ..
        } = ctx;
        let native_port = self.step_lock_ports.get(&(node_id, effective_key)).cloned();
        let should_update_filter = filter.is_some_and(|ft| {
            ft.is_auto_filter || native_port.is_none() || canonical == MODULE_SAMPLER
        });
        if let Some(port) = native_port.as_ref() {
            let native_raw = if canonical == MODULE_POLY_SYNTH && effective_key == PARAM_DRIVE {
                crate::audio_engine_bridge::scale_polysynth_drive_to_timbre(f64::from(val)) as f32
            } else if canonical == MODULE_LADDER_FILTER && effective_key == PARAM_DRIVE {
                val.max(ZERO_F32)
            } else {
                val
            };
            let native_scaled =
                scale_scalar_engine_parameter(canonical, port, f64::from(native_raw));
            step_updates.push((node_id, port.clone(), native_scaled));
            if canonical == MODULE_SYNTH
                && effective_key == PARAM_CUTOFF
                && !params.contains_key(PARAM_FILTER_ENV_AMOUNT)
            {
                step_updates.push((node_id, PORT_SYNTH_ENV_MOD.to_string(), ZERO_F32));
            }
        }
        if should_update_filter && let Some(ft) = filter {
            let af_port_opt = self
                .step_lock_ports
                .get(&(ft.node_id, effective_key))
                .cloned()
                .or_else(|| {
                    (ft.canonical == MODULE_LADDER_FILTER).then(|| {
                        if effective_key == PARAM_RESONANCE {
                            PARAM_RES.to_string()
                        } else {
                            effective_key.to_string()
                        }
                    })
                });
            if let Some(af_port) = af_port_opt {
                let af_raw = if effective_key == PARAM_DRIVE {
                    val.max(ZERO_F32)
                } else {
                    val
                };
                let af_scaled =
                    scale_scalar_engine_parameter(ft.canonical, &af_port, f64::from(af_raw));
                step_updates.push((ft.node_id, af_port, af_scaled));
                return;
            }
        }
        if native_port.is_none() {
            self.report_step_lock_issue(target_id, node_id, effective_key, StepLockIssue::NoPort);
        }
    }

    fn apply_single_step_lock_key(
        &mut self,
        ctx: StepLockApplyCtx<'_>,
        effective_key: &'static str,
        val: f32,
        params: &HashMap<String, serde_json::Value>,
        step_updates: &mut Vec<(NodeId, String, f32)>,
    ) {
        const SYNTH_MAX_PITCH_ST: f32 = 24.0;
        let StepLockApplyCtx {
            target_id,
            node_id,
            canonical,
            midi_num,
            ..
        } = ctx;
        if matches!(effective_key, PARAM_CUTOFF | PARAM_RESONANCE)
            || (effective_key == PARAM_DRIVE && canonical != MODULE_DRUM_MACHINE)
        {
            self.push_filter_step_lock_updates(ctx, effective_key, val, params, step_updates);
        } else if canonical == MODULE_DRUM_MACHINE {
            if let Some(pad_idx) = DrumMachineNode::pad_for_note(midi_num) {
                self.apply_drum_step_lock_key(
                    (target_id, node_id, canonical, pad_idx),
                    effective_key,
                    val,
                    params,
                    step_updates,
                );
            }
        } else if canonical == MODULE_POLY_SYNTH && effective_key == PARAM_PITCH {
            let pitch_unit = params
                .get("__drum_pitch_unit")
                .and_then(serde_json::Value::as_str);
            let base_pitch = self
                .lookup_node_param_baseline(target_id, node_id, canonical, PARAM_PITCH)
                .unwrap_or(1.0);
            let target_pitch = if pitch_unit == Some("st") {
                (base_pitch * libm::exp2f(val / SEMITONES_PER_OCTAVE_F32)).max(MIN_POLY_PITCH_RATIO)
            } else {
                val.max(MIN_POLY_PITCH_RATIO)
            };
            step_updates.push((node_id, PARAM_PITCH.to_string(), target_pitch));
        } else if canonical == MODULE_SYNTH && effective_key == PARAM_PITCH {
            let base_pitch = self
                .lookup_node_param_baseline(target_id, node_id, canonical, PARAM_PITCH)
                .unwrap_or(0.0);
            step_updates.push((
                node_id,
                PARAM_PITCH.to_string(),
                (base_pitch + val).clamp(-SYNTH_MAX_PITCH_ST, SYNTH_MAX_PITCH_ST),
            ));
        } else if canonical == MODULE_SAMPLER && effective_key == PARAM_PITCH {
            let Some(base_pitch) = self.lookup_node_param_baseline(
                target_id,
                node_id,
                canonical,
                PORT_SAMPLER_PITCH_OFFSET,
            ) else {
                self.report_step_lock_issue(
                    target_id,
                    node_id,
                    effective_key,
                    StepLockIssue::NoPort,
                );
                return;
            };
            step_updates.push((
                node_id,
                PORT_SAMPLER_PITCH_OFFSET.to_string(),
                base_pitch + val,
            ));
        } else if canonical == MODULE_SAMPLER && effective_key == PARAM_SAMPLE_OFFSET {
            step_updates.push((
                node_id,
                PORT_SAMPLER_SAMPLE_START.to_string(),
                val.clamp(0.0, 1.0),
            ));
        } else {
            self.queue_routed_step_lock(
                target_id,
                node_id,
                canonical,
                effective_key,
                val,
                step_updates,
            );
        }
    }

    fn queue_routed_step_lock(
        &mut self,
        target_id: &str,
        node_id: NodeId,
        canonical: &str,
        lock_key: &'static str,
        value: f32,
        step_updates: &mut Vec<(NodeId, String, f32)>,
    ) {
        if let Some(port) = self.step_lock_ports.get(&(node_id, lock_key)).cloned() {
            let scaled = if lock_key == PARAM_GAIN {
                let linear_scale = if value < 0.0 {
                    audio_engine::fast_math::db_to_linear(value)
                } else {
                    value
                };
                let baseline = self
                    .locked_param_baselines
                    .get(&(node_id, port.clone()))
                    .copied()
                    .or_else(|| {
                        self.lookup_node_param_baseline(target_id, node_id, canonical, &port)
                    })
                    .unwrap_or(1.0);
                (baseline * linear_scale).max(0.0)
            } else {
                crate::audio_engine_bridge::scale_scalar_engine_parameter(
                    canonical,
                    &port,
                    f64::from(value),
                )
            };
            step_updates.push((node_id, port, scaled));
        } else {
            self.report_step_lock_issue(target_id, node_id, lock_key, StepLockIssue::NoPort);
        }
    }

    fn report_step_lock_issue(
        &mut self,
        target_id: &str,
        node_id: NodeId,
        name: &str,
        issue: StepLockIssue,
    ) {
        if !self
            .reported_step_lock_issues
            .insert((node_id, name.to_string(), issue))
        {
            return;
        }
        let consequence = issue.consequence();
        #[cfg(feature = "std")]
        std::eprintln!("[AudioRuntime] step lock `{name}` on `{target_id}` {consequence}");
        #[cfg(not(feature = "std"))]
        audio_engine::logging::warn!(
            "[AudioRuntime] step lock `{name}` on `{target_id}` {consequence}"
        );
    }

    fn record_step_lock_baselines(
        &mut self,
        target_id: &str,
        canonical: &str,
        step_updates: &[(NodeId, String, f32)],
    ) {
        for (upd_node_id, upd_param, _) in step_updates {
            let key = (*upd_node_id, upd_param.clone());
            if self.locked_param_baselines.contains_key(&key) {
                continue;
            }
            match self.lookup_node_param_baseline(target_id, *upd_node_id, canonical, upd_param) {
                Some(baseline) => {
                    self.locked_param_baselines.insert(key, baseline);
                }
                None => self.report_step_lock_issue(
                    target_id,
                    *upd_node_id,
                    upd_param,
                    StepLockIssue::NoBaseline,
                ),
            }
        }
    }

    fn take_released_step_locks(
        &mut self,
        node_id: NodeId,
        auto_filter_node_id: Option<NodeId>,
        pad_scope: Option<usize>,
        step_updates: &[(NodeId, String, f32)],
    ) -> Vec<(NodeId, String, f32)> {
        let baselines = &self.locked_param_baselines;
        let mut restores = Vec::new();
        self.active_step_locks
            .retain(|(locked_node, locked_param)| {
                let pad_matches = match (pad_scope, parse_drum_pad_port_index(locked_param)) {
                    (Some(cur_pad), Some(locked_pad)) => locked_pad == cur_pad,
                    _ => true,
                };
                let released = (*locked_node == node_id
                    || Some(*locked_node) == auto_filter_node_id)
                    && pad_matches
                    && !step_updates
                        .iter()
                        .any(|(u_id, u_p, _)| u_id == locked_node && u_p == locked_param);
                if released
                    && let Some(&baseline) = baselines.get(&(*locked_node, locked_param.clone()))
                {
                    restores.push((*locked_node, locked_param.clone(), baseline));
                }
                !released
            });
        restores
    }

    fn lookup_node_param_baseline(
        &self,
        target_id: &str,
        upd_node_id: NodeId,
        canonical: &str,
        resolved_param: &str,
    ) -> Option<f32> {
        let configured_node = self
            .current_graph
            .as_ref()
            .and_then(|g| g.nodes.get(target_id));
        if canonical == MODULE_SAMPLER
            && resolved_param == PORT_SAMPLER_PITCH_OFFSET
            && let Some(pitch) = configured_node.and_then(|node| {
                [
                    PORT_SAMPLER_PITCH_OFFSET,
                    PARAM_PITCH,
                    PARAM_PITCH_SHIFT,
                    PARAM_TRANSPOSE,
                ]
                .iter()
                .find_map(|key| node.params.get(*key).and_then(serde_json::Value::as_f64))
            })
        {
            return Some(pitch as f32);
        }
        if let Some(&captured) = self
            .locked_param_baselines
            .get(&(upd_node_id, resolved_param.to_string()))
        {
            return Some(captured);
        }
        if canonical == MODULE_DRUM_MACHINE {
            return self.configured_drum_pad_value(target_id, resolved_param);
        }
        None
    }

    fn configured_drum_pad_value(&self, target_id: &str, pad_param: &str) -> Option<f32> {
        let node = self.current_graph.as_ref()?.nodes.get(target_id)?;
        let mut translated = HashMap::new();
        translate_drum_params_from_config(&node.params, &mut translated);
        if let Some(&val) = translated.get(pad_param) {
            return Some(val);
        }
        #[cfg(feature = "std")]
        {
            static DEFAULT_DRUM_PAD_PARAMS: std::sync::OnceLock<
                std::sync::Mutex<HashMap<String, Option<f32>>>,
            > = std::sync::OnceLock::new();
            let cache =
                DEFAULT_DRUM_PAD_PARAMS.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
            let cached_opt = {
                let guard = match cache.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                guard.get(pad_param).copied()
            };
            if let Some(cached) = cached_opt {
                return cached;
            }
            let probe = create_audio_module(MODULE_DRUM_MACHINE);
            let val = probe
                .get_parameter(pad_param)
                .and_then(|value| value.as_control());
            {
                let mut guard = match cache.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                guard.insert(pad_param.to_string(), val);
            }
            val
        }
        #[cfg(not(feature = "std"))]
        {
            let probe = create_audio_module(MODULE_DRUM_MACHINE);
            probe
                .get_parameter(pad_param)
                .and_then(|value| value.as_control())
        }
    }

    #[must_use]
    fn normalize_drum_step_lock_hz(&self, target_id: &str, hz: f32) -> f32 {
        let empty_params = HashMap::new();
        let node_params = self
            .current_graph
            .as_ref()
            .and_then(|g| g.nodes.get(target_id))
            .map_or(&empty_params, |n| &n.params);
        crate::audio_engine_bridge::translate_runtime_param_updates(
            MODULE_DRUM_MACHINE,
            node_params,
            "__hz_pitch",
            f64::from(hz),
        )
        .first()
        .map_or(0.5, |(_, v)| *v)
    }

    fn apply_drum_step_lock_key(
        &mut self,
        (target_id, node_id, canonical, pad_idx): (&str, NodeId, &str, usize),
        effective_key: &'static str,
        val: f32,
        params: &HashMap<String, serde_json::Value>,
        step_updates: &mut Vec<(NodeId, String, f32)>,
    ) {
        const DRUM_SEMITONE_SPAN: f32 = 24.0;
        const DRUM_HZ_SPLIT: f32 = 16.0;
        const MAX_SLICE_START: f32 = 0.99;

        match effective_key {
            PARAM_PITCH => {
                let pad_port = format!("pad{pad_idx}_pitch");
                let pitch_unit = params
                    .get("__drum_pitch_unit")
                    .and_then(serde_json::Value::as_str);
                let norm_pitch = match pitch_unit {
                    Some("st") => {
                        let base_pitch = self
                            .lookup_node_param_baseline(target_id, node_id, canonical, &pad_port)
                            .unwrap_or(0.5);
                        (base_pitch + val / DRUM_SEMITONE_SPAN).clamp(0.0, 1.0)
                    }
                    Some("hz") => self.normalize_drum_step_lock_hz(target_id, val),
                    _ if (0.0..=1.0).contains(&val) => val,
                    _ if val > DRUM_HZ_SPLIT => self.normalize_drum_step_lock_hz(target_id, val),
                    _ => (0.5 + val / DRUM_SEMITONE_SPAN).clamp(0.0, 1.0),
                };
                step_updates.push((node_id, pad_port, norm_pitch));
            }
            PARAM_DECAY => step_updates.push((
                node_id,
                format!("pad{pad_idx}_decay"),
                crate::audio_engine_bridge::normalize_decay_ms(val),
            )),
            PARAM_TONE => {
                step_updates.push((node_id, format!("pad{pad_idx}_tone"), val.clamp(0.0, 1.0)));
            }
            PARAM_DRIVE => {
                let d = val.clamp(0.0, 1.0);
                step_updates.push((node_id, format!("pad{pad_idx}_comp"), d));
                step_updates.push((node_id, format!("pad{pad_idx}_snap"), d));
            }
            PARAM_GAIN => {
                const MAX_PAD_GAIN: f32 = 4.0;
                let pad_port = format!("pad{pad_idx}_gain");
                let linear_scale = if val < 0.0 {
                    audio_engine::fast_math::db_to_linear(val)
                } else {
                    val
                };
                let base_gain = self
                    .lookup_node_param_baseline(target_id, node_id, canonical, &pad_port)
                    .unwrap_or(1.0);
                step_updates.push((
                    node_id,
                    pad_port,
                    (base_gain * linear_scale).clamp(0.0, MAX_PAD_GAIN),
                ));
            }
            PARAM_SAMPLE_OFFSET => step_updates.push((
                node_id,
                format!("pad{pad_idx}_slice_start"),
                val.clamp(0.0, MAX_SLICE_START),
            )),
            _ => self.queue_routed_step_lock(
                target_id,
                node_id,
                canonical,
                effective_key,
                val,
                step_updates,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{compile, runtime::AudioRuntime};

    const SR: f32 = 48_000.0;
    const RENDER_SECS: f32 = 2.0;
    const LOCKED_RATIO_MIN: f32 = 0.20;
    const LOCKED_RATIO_MAX: f32 = 0.30;
    const RESTORE_RATIO_MIN: f32 = 0.97;
    const RESTORE_RATIO_MAX: f32 = 1.03;

    fn slice_rms(samples: &[f32], s0: f32, s1: f32) -> f32 {
        let a = ((s0 * SR) as usize).min(samples.len());
        let b = ((s1 * SR) as usize).min(samples.len());
        let win = &samples[a..b];
        let sq: f64 = win.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
        (sq / (win.len() as f64)).sqrt() as f32
    }

    #[test]
    fn step_lock_gain_db_and_linear_match_expected_ratios_and_restore() {
        let unlocked_src = "bpm: 120\nmastering: #raw\nautomix: false\n\
            lead = Saw(cutoff: 3khz, attack: 2ms, decay: 80ms, sustain: 0.8, release: 15ms)\n\
            #a 1bar {\n    lead [C3 _ _ _  C3 _ _ _  C3 _ _ _  C3 _ _ _]\n}\n";
        let locked_src = "bpm: 120\nmastering: #raw\nautomix: false\n\
            lead = Saw(cutoff: 3khz, attack: 2ms, decay: 80ms, sustain: 0.8, release: 15ms)\n\
            #a 1bar {\n    lead [C3(gain: -12db) _ _ _  C3 _ _ _  C3(gain: 0.25) _ _ _  C3 _ _ _]\n}\n";
        let g_un = compile(unlocked_src).graph.expect("unlocked graph");
        let g_lo = compile(locked_src).graph.expect("locked graph");
        let mut rt_un = AudioRuntime::new(SR);
        rt_un.load_graph(g_un, false);
        let (ref_l, _) = rt_un.render_offline(RENDER_SECS);
        let mut rt_lo = AudioRuntime::new(SR);
        rt_lo.load_graph(g_lo, false);
        let (loc_l, _) = rt_lo.render_offline(RENDER_SECS);

        let r0 = slice_rms(&ref_l, 0.0, 0.40);
        let r1 = slice_rms(&ref_l, 0.5, 0.90);
        let r2 = slice_rms(&ref_l, 1.0, 1.40);
        let r3 = slice_rms(&ref_l, 1.5, 1.90);
        let l0 = slice_rms(&loc_l, 0.0, 0.40);
        let l1 = slice_rms(&loc_l, 0.5, 0.90);
        let l2 = slice_rms(&loc_l, 1.0, 1.40);
        let l3 = slice_rms(&loc_l, 1.5, 1.90);
        assert!((LOCKED_RATIO_MIN..=LOCKED_RATIO_MAX).contains(&(l0 / r0)));
        assert!((RESTORE_RATIO_MIN..=RESTORE_RATIO_MAX).contains(&(l1 / r1)));
        assert!((LOCKED_RATIO_MIN..=LOCKED_RATIO_MAX).contains(&(l2 / r2)));
        assert!((RESTORE_RATIO_MIN..=RESTORE_RATIO_MAX).contains(&(l3 / r3)));
    }
}
