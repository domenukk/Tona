//! Per-step parameter lock port resolution, baseline capture, companion filter routing,
//! MPE `PitchBend` computation, `Sampler` `reverse`, and unlocked baseline restoration (`M38.2`).

use std::{
    borrow::Cow,
    cell::RefCell,
    collections::{HashMap, HashSet},
};

use audio_engine::{
    AudioCommand, NodeId, RealtimeAudioDriver,
    fast_math::db_to_linear,
    graph::{DataValue, GraphMessage, LoopMode},
    modules::drum_machine::DrumMachineNode,
};
use tonalang::{
    audio_engine_bridge::{
        create_audio_module, instrument_params::is_filter_topology_module, module_registry,
        normalize_decay_ms, resolve_canonical_module, resolve_parameter_name,
        scale_polysynth_drive_to_timbre, scale_scalar_engine_parameter,
    },
    evaluator::AUTO_FILTER_SUFFIX,
    runtime::mpe_allocator::MPE_DEFAULT_BEND_RANGE_SEMITONES,
    types::{
        ScheduledEvent,
        constants::{
            MODULE_DRUM_MACHINE, MODULE_HIGH_PASS, MODULE_LADDER_FILTER, MODULE_POLY_SYNTH,
            MODULE_SAMPLER, MODULE_SYNTH, PARAM_BEND, PARAM_CUTOFF, PARAM_DECAY, PARAM_DRIVE,
            PARAM_FILTER_ENV_AMOUNT, PARAM_GAIN, PARAM_NOTE, PARAM_PAN, PARAM_PITCH,
            PARAM_PITCH_SHIFT, PARAM_PRESSURE, PARAM_RES, PARAM_RESONANCE, PARAM_SAMPLE_OFFSET,
            PARAM_SLICE_COUNT, PARAM_TIMBRE, PARAM_TONE, PARAM_VELOCITY, is_terminal_node,
        },
    },
};

use super::{
    super::audio_sync::{NativeScheduledSequence, SECONDS_PER_MINUTE},
    EVENT_PARAM_NOTES,
};

const PORT_SYNTH_ENV_MOD: &str = "env_mod";
const PORT_SAMPLER_PITCH_OFFSET: &str = "pitch_offset";
const PORT_SAMPLER_SAMPLE_START: &str = "sample_start";
const PORT_SAMPLER_REVERSE: &str = "reverse";

#[derive(Debug, Default)]
struct NativeStepLockTracker {
    synced_compile_count: u64,
    baselines: HashMap<(NodeId, String), f32>,
    active_step_locks: HashSet<(NodeId, String)>,
    active_sampler_reverse: HashMap<NodeId, bool>,
    sampler_durations_secs: HashMap<NodeId, f64>,
}

thread_local! {
    static STEP_LOCK_TRACKER: RefCell<NativeStepLockTracker> = RefCell::new(NativeStepLockTracker::default());
}

pub(super) fn record_sampler_duration_secs(node_id: NodeId, dur_secs: f64) {
    STEP_LOCK_TRACKER.with(|cell| {
        cell.borrow_mut()
            .sampler_durations_secs
            .insert(node_id, dur_secs);
    });
}

fn is_truthy_reverse_flag(val: &serde_json::Value) -> bool {
    val.as_bool() == Some(true)
        || val.as_f64().is_some_and(|f| f.abs() > 0.5)
        || val
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("true") || s.trim() == "1")
}

fn parse_drum_pad_port_index(param_name: &str) -> Option<usize> {
    const DECIMAL_RADIX: usize = 10;
    let (digits, _) = param_name.strip_prefix("pad")?.split_once('_')?;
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

fn lookup_or_probe_baseline(
    tracker: &mut NativeStepLockTracker,
    seq: &NativeScheduledSequence,
    node_id: NodeId,
    canonical: &str,
    port: &str,
) -> f32 {
    let key = (node_id, String::from(port));
    if let Some(&v) = tracker.baselines.get(&key) {
        return v;
    }
    let probed = if port == PORT_SAMPLER_REVERSE {
        0.0
    } else {
        let probe = create_audio_module(canonical);
        match probe.get_parameter(port) {
            Some(DataValue::Control(v)) => v,
            _ => probe
                .parameters()
                .into_iter()
                .find(|pd| pd.name == port)
                .map(|pd| pd.default)
                .or_else(|| {
                    module_registry()
                        .get_parameter_definition(canonical, port)
                        .map(|p| p.default)
                })
                .unwrap_or(0.0),
        }
    };
    let val = seq.applied_params.get(&key).copied().unwrap_or(probed);
    tracker.baselines.insert(key, val);
    val
}

fn resolve_companion_filter_node(
    seq: &NativeScheduledSequence,
    target_id: &str,
) -> Option<(NodeId, String)> {
    let auto_id = format!("{target_id}{AUTO_FILTER_SUFFIX}");
    if let Some(&nid) = seq.name_to_id.get(&auto_id) {
        let canon = seq
            .node_types
            .get(&auto_id)
            .cloned()
            .unwrap_or_else(|| String::from(MODULE_LADDER_FILTER));
        return Some((nid, canon));
    }
    let graph = seq.last_compiled_graph.as_ref()?;
    let mut cur = target_id;
    let mut fallback: Option<(NodeId, String)> = None;
    for _ in 0..16_usize {
        let Some(conn) = graph.connections.iter().find(|c| {
            c.source_id == cur
                && !c.is_modulation
                && c.target_param.is_none()
                && !is_terminal_node(&c.target_id)
        }) else {
            break;
        };
        cur = conn.target_id.as_str();
        if let Some(cfg) = graph.nodes.get(cur) {
            let stage_canon = resolve_canonical_module(&cfg.module_type);
            if is_filter_topology_module(&stage_canon)
                && let Some(&stage_nid) = seq.name_to_id.get(cur)
            {
                if stage_canon != MODULE_HIGH_PASS {
                    return Some((stage_nid, stage_canon));
                }
                if fallback.is_none() {
                    fallback = Some((stage_nid, stage_canon));
                }
            }
        }
    }
    fallback
}

fn send_step_lock_param(
    seq: &mut NativeScheduledSequence,
    node_id: NodeId,
    port: String,
    val: f32,
    driver: &RealtimeAudioDriver,
) {
    seq.applied_params.insert((node_id, port.clone()), val);
    if port != PORT_SAMPLER_REVERSE
        && let Err(err) =
            driver.send_graph_command(AudioCommand::UpdateParam(node_id, Cow::Owned(port), val))
    {
        tracing::debug!("Failed to send step-lock UpdateParam on {node_id:?}: {err}");
    }
}

fn apply_drum_pad_lock(
    tracker: &mut NativeStepLockTracker,
    seq: &NativeScheduledSequence,
    node_id: NodeId,
    pad: usize,
    key: &str,
    val: f32,
    updates: &mut Vec<(NodeId, String, f32)>,
) {
    match key {
        PARAM_PITCH => {
            let port = format!("pad{pad}_pitch");
            let base = lookup_or_probe_baseline(tracker, seq, node_id, MODULE_DRUM_MACHINE, &port);
            updates.push((node_id, port, (base + val / 24.0).clamp(0.0, 1.0)));
        }
        PARAM_DECAY => {
            let port = format!("pad{pad}_decay");
            let _base = lookup_or_probe_baseline(tracker, seq, node_id, MODULE_DRUM_MACHINE, &port);
            updates.push((node_id, port, normalize_decay_ms(val)));
        }
        PARAM_TONE => {
            let port = format!("pad{pad}_tone");
            let _base = lookup_or_probe_baseline(tracker, seq, node_id, MODULE_DRUM_MACHINE, &port);
            updates.push((node_id, port, val.clamp(0.0, 1.0)));
        }
        PARAM_DRIVE => {
            let d = val.clamp(0.0, 1.0);
            for sfx in ["comp", "snap"] {
                let port = format!("pad{pad}_{sfx}");
                let _base =
                    lookup_or_probe_baseline(tracker, seq, node_id, MODULE_DRUM_MACHINE, &port);
                updates.push((node_id, port, d));
            }
        }
        PARAM_GAIN => {
            let port = format!("pad{pad}_gain");
            let base = lookup_or_probe_baseline(tracker, seq, node_id, MODULE_DRUM_MACHINE, &port);
            let lin = if val < 0.0 { db_to_linear(val) } else { val };
            updates.push((node_id, port, (base * lin).clamp(0.0, 4.0)));
        }
        PARAM_SAMPLE_OFFSET => {
            let port = format!("pad{pad}_slice_start");
            let _base = lookup_or_probe_baseline(tracker, seq, node_id, MODULE_DRUM_MACHINE, &port);
            updates.push((node_id, port, val.clamp(0.0, 0.99)));
        }
        _ => {}
    }
}

fn collect_step_lock_updates(
    tracker: &mut NativeStepLockTracker,
    seq: &NativeScheduledSequence,
    (ev, node_id, canonical, midi_num): (&ScheduledEvent, NodeId, &str, u8),
    filter_node: Option<&(NodeId, String)>,
) -> Vec<(NodeId, String, f32)> {
    let mut updates = Vec::new();
    let is_mpe = canonical != MODULE_DRUM_MACHINE && canonical != MODULE_SAMPLER;
    let probe = create_audio_module(canonical);
    let def = probe.definition();
    let param_defs = probe.parameters();
    let has_port = |p: &str| {
        matches!(probe.get_parameter(p), Some(DataValue::Control(_)))
            || def.inputs.iter().any(|i| i.name == p)
            || param_defs.iter().any(|pd| pd.name == p)
    };

    for (raw_key, json_val) in &ev.params {
        if matches!(
            raw_key.as_str(),
            PARAM_NOTE
                | EVENT_PARAM_NOTES
                | PARAM_VELOCITY
                | "duration"
                | "duration_beats"
                | "source"
                | PARAM_BEND
                | PARAM_TIMBRE
                | PARAM_PRESSURE
                | "__drum_pitch_unit"
        ) {
            continue;
        }
        if canonical == MODULE_SAMPLER && raw_key == PORT_SAMPLER_REVERSE {
            updates.push((
                node_id,
                String::from(PORT_SAMPLER_REVERSE),
                if is_truthy_reverse_flag(json_val) {
                    1.0
                } else {
                    0.0
                },
            ));
            continue;
        }
        let Some(val) = json_val.as_f64().map(|v| v as f32) else {
            continue;
        };
        let key = match raw_key.as_str() {
            PARAM_RES => PARAM_RESONANCE,
            PARAM_PITCH_SHIFT => PARAM_PITCH,
            other => other,
        };
        if is_mpe && key == PARAM_PITCH {
            continue;
        }
        if key == PARAM_PAN {
            let port = (canonical == MODULE_DRUM_MACHINE)
                .then(|| DrumMachineNode::pad_for_note(midi_num))
                .flatten()
                .map_or_else(|| String::from(PARAM_PAN), |p| format!("pad{p}_pan"));
            let _base = lookup_or_probe_baseline(tracker, seq, node_id, canonical, &port);
            updates.push((node_id, port, val.clamp(-1.0, 1.0)));
        } else if canonical == MODULE_SAMPLER && key == PARAM_PITCH {
            let base = lookup_or_probe_baseline(
                tracker,
                seq,
                node_id,
                canonical,
                PORT_SAMPLER_PITCH_OFFSET,
            );
            updates.push((
                node_id,
                String::from(PORT_SAMPLER_PITCH_OFFSET),
                (base + val).clamp(-24.0, 24.0),
            ));
        } else if canonical == MODULE_SAMPLER && key == PARAM_SAMPLE_OFFSET {
            let _base = lookup_or_probe_baseline(
                tracker,
                seq,
                node_id,
                canonical,
                PORT_SAMPLER_SAMPLE_START,
            );
            updates.push((
                node_id,
                String::from(PORT_SAMPLER_SAMPLE_START),
                val.clamp(0.0, 1.0),
            ));
        } else if canonical == MODULE_SAMPLER && key == "offset" {
            let _base = lookup_or_probe_baseline(
                tracker,
                seq,
                node_id,
                canonical,
                PORT_SAMPLER_SAMPLE_START,
            );
            let norm = if !ev.params.contains_key(PARAM_SLICE_COUNT)
                && !ev.params.contains_key("slice_index")
                && let Some(&dur_secs) = tracker.sampler_durations_secs.get(&node_id)
                && dur_secs > 1e-6
            {
                let bpm = seq
                    .last_compiled_graph
                    .as_ref()
                    .map_or(120.0, |g| g.bpm.max(1.0));
                let rate = ev
                    .params
                    .get("playback_rate")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0);
                ((f64::from(val) * (SECONDS_PER_MINUTE / bpm) * rate) / dur_secs).clamp(0.0, 1.0)
                    as f32
            } else {
                val.clamp(0.0, 1.0)
            };
            updates.push((node_id, String::from(PORT_SAMPLER_SAMPLE_START), norm));
        } else if canonical == MODULE_DRUM_MACHINE
            && let Some(pad) = DrumMachineNode::pad_for_note(midi_num)
        {
            apply_drum_pad_lock(tracker, seq, node_id, pad, key, val, &mut updates);
        } else if matches!(key, PARAM_CUTOFF | PARAM_RESONANCE | PARAM_DRIVE) {
            let resolved = resolve_parameter_name(canonical, key);
            if has_port(&resolved) && canonical != MODULE_SAMPLER {
                let _base = lookup_or_probe_baseline(tracker, seq, node_id, canonical, &resolved);
                let raw = if canonical == MODULE_POLY_SYNTH && key == PARAM_DRIVE {
                    scale_polysynth_drive_to_timbre(f64::from(val)) as f32
                } else {
                    val
                };
                updates.push((
                    node_id,
                    resolved.clone(),
                    scale_scalar_engine_parameter(canonical, &resolved, f64::from(raw)),
                ));
                if canonical == MODULE_SYNTH
                    && key == PARAM_CUTOFF
                    && !ev.params.contains_key(PARAM_FILTER_ENV_AMOUNT)
                {
                    let _env_b = lookup_or_probe_baseline(
                        tracker,
                        seq,
                        node_id,
                        canonical,
                        PORT_SYNTH_ENV_MOD,
                    );
                    updates.push((node_id, String::from(PORT_SYNTH_ENV_MOD), 0.0));
                }
            }
            let auto_flt = seq
                .name_to_id
                .contains_key(&format!("{}{AUTO_FILTER_SUFFIX}", ev.target_id));
            if let Some(&(fid, ref fcanon)) = filter_node
                && (!has_port(&resolved) || canonical == MODULE_SAMPLER || auto_flt)
            {
                let fport = if fcanon == MODULE_LADDER_FILTER && key == PARAM_RESONANCE {
                    String::from(PARAM_RES)
                } else {
                    resolve_parameter_name(fcanon, key)
                };
                let _fbase = lookup_or_probe_baseline(tracker, seq, fid, fcanon, &fport);
                updates.push((
                    fid,
                    fport.clone(),
                    scale_scalar_engine_parameter(fcanon, &fport, f64::from(val)),
                ));
            }
        } else {
            let resolved = resolve_parameter_name(canonical, key);
            if has_port(&resolved) {
                let base = lookup_or_probe_baseline(tracker, seq, node_id, canonical, &resolved);
                let scaled = if key == PARAM_GAIN {
                    (base * if val < 0.0 { db_to_linear(val) } else { val }).max(0.0)
                } else {
                    scale_scalar_engine_parameter(canonical, &resolved, f64::from(val))
                };
                updates.push((node_id, resolved, scaled));
            }
        }
    }
    updates
}

pub(super) fn apply_event_step_locks_and_restores(
    seq: &mut NativeScheduledSequence,
    (ev, node_id, canonical, midi_num): (&ScheduledEvent, NodeId, &str, u8),
    driver: &RealtimeAudioDriver,
) {
    STEP_LOCK_TRACKER.with(|cell| {
        let mut tracker = cell.borrow_mut();
        if tracker.synced_compile_count != seq.graph_compile_count {
            tracker.baselines.clear();
            let valid: HashSet<NodeId> = seq.name_to_id.values().copied().collect();
            tracker
                .active_step_locks
                .retain(|(id, _)| valid.contains(id));
            tracker
                .active_sampler_reverse
                .retain(|id, _| valid.contains(id));
            tracker.synced_compile_count = seq.graph_compile_count;
        }
        for (k, &v) in &seq.applied_params {
            if !tracker.active_step_locks.contains(k) {
                tracker.baselines.insert(k.clone(), v);
            }
        }

        let filter_node = resolve_companion_filter_node(seq, &ev.target_id);
        let filter_nid = filter_node.as_ref().map(|&(id, _)| id);
        let step_updates = collect_step_lock_updates(
            &mut tracker,
            seq,
            (ev, node_id, canonical, midi_num),
            filter_node.as_ref(),
        );

        if canonical == MODULE_SAMPLER {
            let base_rev = seq
                .last_compiled_graph
                .as_ref()
                .and_then(|g| g.nodes.get(&ev.target_id)?.params.get(PORT_SAMPLER_REVERSE))
                .is_some_and(is_truthy_reverse_flag);
            tracker
                .baselines
                .entry((node_id, String::from(PORT_SAMPLER_REVERSE)))
                .or_insert(if base_rev { 1.0 } else { 0.0 });
            let desired_rev = ev
                .params
                .get(PORT_SAMPLER_REVERSE)
                .map_or(base_rev, is_truthy_reverse_flag);
            if tracker.active_sampler_reverse.get(&node_id).copied() != Some(desired_rev) {
                let mode = if desired_rev {
                    LoopMode::Reverse
                } else {
                    LoopMode::Off
                };
                if let Err(err) = driver.send_graph_command(AudioCommand::SendNodeMessage(
                    node_id,
                    GraphMessage::SetLoopMode(mode),
                )) {
                    tracing::debug!("Failed to send SetLoopMode on {node_id:?}: {err}");
                }
                tracker.active_sampler_reverse.insert(node_id, desired_rev);
            }
        }

        let pad_scope = (canonical == MODULE_DRUM_MACHINE)
            .then(|| DrumMachineNode::pad_for_note(midi_num))
            .flatten();
        let snap = tracker.baselines.clone();
        let mut restores = Vec::new();
        tracker.active_step_locks.retain(|(ln, lp)| {
            let pad_ok = match (pad_scope, parse_drum_pad_port_index(lp)) {
                (Some(cur), Some(locked)) => cur == locked,
                _ => true,
            };
            let rel = (*ln == node_id || Some(*ln) == filter_nid)
                && pad_ok
                && !step_updates
                    .iter()
                    .any(|(u_id, u_p, _)| u_id == ln && u_p == lp);
            if rel && let Some(&bv) = snap.get(&(*ln, lp.clone())) {
                restores.push((*ln, lp.clone(), bv));
            }
            !rel
        });
        for (r_node, r_port, r_val) in restores {
            send_step_lock_param(seq, r_node, r_port, r_val, driver);
        }
        for (u_node, u_port, u_val) in step_updates {
            tracker.active_step_locks.insert((u_node, u_port.clone()));
            send_step_lock_param(seq, u_node, u_port, u_val, driver);
        }
    });
}

#[must_use]
pub(super) fn resolve_mpe_pitch_bend_norm(
    ev: &ScheduledEvent,
    canonical: &str,
    midi_num: u8,
    exact_midi: f32,
) -> f32 {
    let fractional_st = exact_midi - f32::from(midi_num);
    let bend_st = ev
        .params
        .get(PARAM_BEND)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0) as f32;
    let pitch_st = if canonical != MODULE_SAMPLER && canonical != MODULE_DRUM_MACHINE {
        ev.params
            .get(PARAM_PITCH)
            .or_else(|| ev.params.get(PARAM_PITCH_SHIFT))
            .and_then(serde_json::Value::as_f64)
            .map_or(0.0, |raw| {
                let is_semitones = ev
                    .params
                    .get("__drum_pitch_unit")
                    .and_then(serde_json::Value::as_str)
                    == Some("st")
                    || canonical == MODULE_SYNTH
                    || ev.params.contains_key(PARAM_PITCH_SHIFT);
                if is_semitones {
                    raw as f32
                } else if canonical == MODULE_POLY_SYNTH && raw > 0.0 {
                    (12.0 * raw.log2()) as f32
                } else {
                    raw as f32
                }
            })
    } else {
        0.0
    };
    ((fractional_st + bend_st + pitch_st) / MPE_DEFAULT_BEND_RANGE_SEMITONES).clamp(-1.0, 1.0)
}
