//! Modulation topology translation, sample buffer upload, metronome driver sync,
//! per-step parameter locks, continuous `EVENT_AUTOMATE` curve evaluation, and MPE
//! `EVENT_NOTE_GLIDE` interpolation for `tona_studio_native` (`M22.2`, `M38.2`).

mod step_locks;

use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use audio_engine::{
    AudioCommand, MidiEvent, NodeId, RealtimeAudioDriver, TimedMidiEvent,
    graph::{GraphMessage, NodeDefinition, PolarityMode, ScalingCurve, patch::ModulationBinding},
    persistence::SerializedWire,
    realtime::RealtimeAudioCommand,
};
use tona_studio_core::StudioCore;
use tonalang::{
    audio_engine_bridge::{
        normalize_parameter_value, resolve_canonical_module, resolve_parameter_name,
    },
    runtime::{
        events::ActiveNoteGlide,
        mpe_allocator::MPE_DEFAULT_BEND_RANGE_SEMITONES,
        resolve_sample_file_path,
        types::{AutomationCurve, SampleBuffer},
    },
    types::{
        CompiledGraph, ScheduledEvent,
        constants::{
            EVENT_AUTOMATE, EVENT_CHORD_OFF, EVENT_NOTE_GLIDE, EVENT_NOTE_OFF, EVENT_NOTE_ON,
            MODULE_AUDIO_CLIP, MODULE_DRUM_MACHINE, MODULE_GRANULAR, MODULE_POLY_SYNTH,
            MODULE_SAMPLER, MODULE_WAVETABLE, NODE_MASTER, PARAM_END_BEAT, PARAM_FROM, PARAM_NOTE,
            PARAM_PARAMETER, PARAM_PRESSURE, PARAM_SLICE_COUNT, PARAM_START_BEAT, PARAM_TIMBRE,
            PARAM_TO, PARAM_TYPE, PARAM_VELOCITY,
        },
    },
};

use self::step_locks::{apply_event_step_locks_and_restores, resolve_mpe_pitch_bend_norm};
use super::audio_sync::{NativeScheduledSequence, PARAM_DIFF_EPSILON};

pub(super) const SAMPLER_SLICE_BASE_NOTE: u8 = 36;
pub(super) const SAMPLER_MELODIC_ROOT_NOTE: u8 = 60;
const SAMPLER_CLIP_ZONE_BASE_NOTE: u8 = 16;
const MAX_SAMPLER_CLIP_ZONES: usize = 96;
const MIDI_CC_MPE_TIMBRE: u8 = 74;
const EVENT_PARAM_NOTES: &str = "notes";

#[inline]
const fn node_id_key(node_id: NodeId) -> usize {
    node_id.0.as_u128() as usize
}

/// Filters `SerializedWire` entries to ports actually declared on the spawned `NodeDefinition`s
/// so parameter-only modulation targets (handled via [`ModulationBinding`]) never fail `compile_topology`.
#[must_use]
pub(super) fn filter_valid_wires(
    wires: &[SerializedWire],
    definitions: &[(NodeId, NodeDefinition)],
) -> Vec<SerializedWire> {
    let def_map: HashMap<NodeId, &NodeDefinition> =
        definitions.iter().map(|(id, def)| (*id, def)).collect();
    wires
        .iter()
        .filter(|w| {
            let src_ok = def_map
                .get(&w.source_node)
                .is_some_and(|d| d.outputs.iter().any(|p| p.name == w.source_port));
            let tgt_ok = def_map
                .get(&w.target_node)
                .is_some_and(|d| d.inputs.iter().any(|p| p.name == w.target_port));
            src_ok && tgt_ok
        })
        .cloned()
        .collect()
}

/// Translates `compiled.connections` (`is_modulation == true`) into [`ModulationBinding`] entries
/// for `AudioCommand::UpdateTopology`.
#[must_use]
pub(super) fn build_topology_modulations(
    compiled: &CompiledGraph,
    name_to_id: &HashMap<String, NodeId>,
    definitions: &[(NodeId, NodeDefinition)],
) -> Vec<ModulationBinding> {
    let def_map: HashMap<NodeId, &NodeDefinition> =
        definitions.iter().map(|(id, def)| (*id, def)).collect();
    let mut bindings = Vec::new();
    for conn in &compiled.connections {
        const DEFAULT_MODULATION_PORT_INDEX: usize = 0;
        if !conn.is_modulation {
            continue;
        }
        let (Some(&src_id), Some(&tgt_id)) = (
            name_to_id.get(&conn.source_id),
            name_to_id.get(&conn.target_id),
        ) else {
            continue;
        };
        let tgt_mod = compiled
            .nodes
            .get(&conn.target_id)
            .map_or_else(String::new, |cfg| {
                resolve_canonical_module(&cfg.module_type)
            });
        let raw_param = conn.target_param.as_deref().unwrap_or("cutoff");
        let resolved_param = resolve_parameter_name(&tgt_mod, raw_param);
        let source_port = conn
            .source_port
            .as_deref()
            .and_then(|sp| {
                def_map
                    .get(&src_id)
                    .and_then(|d| d.outputs.iter().position(|p| p.name == sp))
            })
            .unwrap_or(DEFAULT_MODULATION_PORT_INDEX);
        let target_port = def_map
            .get(&tgt_id)
            .and_then(|d| {
                d.inputs
                    .iter()
                    .position(|p| p.name == resolved_param || p.name == raw_param)
            })
            .unwrap_or(DEFAULT_MODULATION_PORT_INDEX);
        let amount = conn.mod_amount.map_or(1.0, |a| a as f32);
        bindings.push(ModulationBinding {
            source_node: src_id,
            source_port,
            target_node: tgt_id,
            target_port,
            target_parameter: resolved_param,
            amount,
            curve: ScalingCurve::Linear,
            polarity: PolarityMode::Bipolar,
        });
    }
    bindings
}

fn is_sample_backed_module(canonical_mod: &str) -> bool {
    matches!(
        canonical_mod,
        MODULE_SAMPLER
            | MODULE_AUDIO_CLIP
            | MODULE_WAVETABLE
            | MODULE_GRANULAR
            | "Convolution"
            | "DrumRack"
    )
}

fn lookup_sample_buffer<'a>(
    compiled: &'a CompiledGraph,
    node_name: &str,
    cfg: &tonalang::types::AudioNodeConfig,
) -> Option<(String, &'a SampleBuffer)> {
    for key in ["sample", "file", "path", "ir"] {
        if let Some(raw) = cfg.params.get(key).and_then(serde_json::Value::as_str) {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            let short = lower.trim_start_matches("samples/");
            if let Some((matched_key, buf)) = compiled.sample_buffers.iter().find(|(k, _)| {
                let kl = k.to_ascii_lowercase();
                kl == lower || kl == short || kl.trim_start_matches("samples/") == short
            }) {
                return Some((matched_key.clone(), buf));
            }
        }
    }
    compiled
        .sample_buffers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(node_name))
        .map(|(k, v)| (k.clone(), v))
}

struct DecodedDriverSample {
    key: String,
    data: Arc<Vec<f32>>,
    sample_rate: f32,
    channels: usize,
    explicit_slices: Vec<(f32, f32)>,
}

pub(super) fn resolve_project_or_runtime_sample_path(
    raw_ref: &str,
    project_root: Option<&Path>,
) -> Option<PathBuf> {
    let trimmed = raw_ref.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(root) = project_root {
        for cand in [root.join(trimmed), root.join("workspace").join(trimmed)] {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    resolve_sample_file_path(trimmed)
}

fn decode_disk_or_bank_sample(
    compiled: &CompiledGraph,
    node_name: &str,
    cfg: &tonalang::types::AudioNodeConfig,
    project_root: Option<&Path>,
) -> Option<DecodedDriverSample> {
    if let Some((key, buf)) = lookup_sample_buffer(compiled, node_name, cfg)
        && !buf.data.is_empty()
    {
        return Some(DecodedDriverSample {
            key,
            data: Arc::new(buf.data.clone()),
            sample_rate: buf.sample_rate.max(8_000.0),
            channels: buf.channels.max(1),
            explicit_slices: buf.slices.clone(),
        });
    }
    for key in ["sample", "file", "path", "ir"] {
        let Some(serde_json::Value::String(raw)) = cfg.params.get(key) else {
            continue;
        };
        let Some(resolved) = resolve_project_or_runtime_sample_path(raw.trim(), project_root)
        else {
            continue;
        };
        let Some(path_str) = resolved.to_str() else {
            continue;
        };
        match audio_engine::io::AudioFileReader::open(path_str) {
            Ok(reader) => {
                let ch = usize::from(reader.channels).max(1);
                let sr = (reader.sample_rate as f32).max(8_000.0);
                let pcm = reader.read_samples();
                if !pcm.is_empty() {
                    return Some(DecodedDriverSample {
                        key: String::from(path_str),
                        data: Arc::new(pcm),
                        sample_rate: sr,
                        channels: ch,
                        explicit_slices: Vec::new(),
                    });
                }
            }
            Err(err) => {
                tracing::debug!(path = %path_str, "Failed decoding sample for native driver: {err}");
            }
        }
    }
    for ev in &compiled.events {
        if ev.target_id == node_name
            && let Some(serde_json::Value::String(ev_sample)) = ev.params.get("sample")
            && let Some(decoded) = decode_sample_by_ref(compiled, ev_sample, project_root)
        {
            return Some(decoded);
        }
    }
    None
}

fn compute_sampler_slices(
    cfg: &tonalang::types::AudioNodeConfig,
    frames: usize,
    explicit: &[(f32, f32)],
) -> (u8, Option<Vec<(f32, f32)>>) {
    if frames > 0 && !explicit.is_empty() {
        let norm = explicit.iter().all(|&(_, e)| e <= 1.0) && frames > 1;
        let f = frames as f32;
        let slices = explicit
            .iter()
            .map(|&(s, e)| {
                if norm {
                    ((s * f).round(), (e * f).round())
                } else {
                    (s, e)
                }
            })
            .collect();
        return (SAMPLER_SLICE_BASE_NOTE, Some(slices));
    }
    let f64_param = |a: &str, b: &str, def: f64| {
        cfg.params
            .get(a)
            .or_else(|| cfg.params.get(b))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(def)
    };
    let count = cfg
        .params
        .get(PARAM_SLICE_COUNT)
        .or_else(|| cfg.params.get("slices"))
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_f64().filter(|&f| f >= 1.0).map(|f| f.round() as u64))
        });
    if frames > 0
        && let Some(n) = count.map(|c| c as usize)
    {
        let s_r = f64_param("start_ratio", "start", 0.0).clamp(0.0, 0.99);
        let e_r = f64_param("end_ratio", "end", 1.0).clamp(s_r + 0.01, 1.0);
        let t0 = (s_r * frames as f64)
            .round()
            .clamp(0.0, frames.saturating_sub(1) as f64);
        let t1 = (e_r * frames as f64).round().clamp(t0 + 1.0, frames as f64);
        let span = (t1 - t0).max(1.0);
        let slices = (0..n)
            .map(|i| {
                (
                    (t0 + (i as f64) * span / (n as f64)) as f32,
                    (t0 + ((i + 1) as f64) * span / (n as f64)) as f32,
                )
            })
            .collect();
        return (SAMPLER_SLICE_BASE_NOTE, Some(slices));
    }
    (SAMPLER_MELODIC_ROOT_NOTE, None)
}

fn decode_sample_by_ref(
    compiled: &CompiledGraph,
    raw_ref: &str,
    project_root: Option<&Path>,
) -> Option<DecodedDriverSample> {
    let trimmed = raw_ref.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let short = lower.trim_start_matches("samples/");
    if let Some((matched_key, buf)) = compiled.sample_buffers.iter().find(|(k, _)| {
        let kl = k.to_ascii_lowercase();
        kl == lower || kl == short || kl.trim_start_matches("samples/") == short
    }) && !buf.data.is_empty()
    {
        return Some(DecodedDriverSample {
            key: matched_key.clone(),
            data: Arc::new(buf.data.clone()),
            sample_rate: buf.sample_rate.max(8_000.0),
            channels: buf.channels.max(1),
            explicit_slices: buf.slices.clone(),
        });
    }
    let resolved = resolve_project_or_runtime_sample_path(trimmed, project_root)?;
    let path_str = resolved.to_str()?;
    match audio_engine::io::AudioFileReader::open(path_str) {
        Ok(reader) => {
            let ch = usize::from(reader.channels).max(1);
            let sr = (reader.sample_rate as f32).max(8_000.0);
            let pcm = reader.read_samples();
            (!pcm.is_empty()).then(|| DecodedDriverSample {
                key: String::from(path_str),
                data: Arc::new(pcm),
                sample_rate: sr,
                channels: ch,
                explicit_slices: Vec::new(),
            })
        }
        Err(err) => {
            tracing::debug!(path = %path_str, "Failed decoding clip zone sample: {err}");
            None
        }
    }
}

fn upload_per_clip_sampler_zones(
    seq: &mut NativeScheduledSequence,
    compiled: &CompiledGraph,
    node_name: &str,
    node_id: NodeId,
    project_root: Option<&Path>,
    audio_driver: &RealtimeAudioDriver,
) {
    let mut distinct_refs: Vec<String> = Vec::new();
    for ev in &compiled.events {
        if ev.target_id == node_name
            && !ev.params.contains_key("slice_index")
            && let Some(serde_json::Value::String(s)) = ev.params.get("sample")
        {
            let low = s.trim().to_ascii_lowercase();
            if !low.is_empty() && !distinct_refs.contains(&low) {
                distinct_refs.push(low);
            }
        }
    }
    if distinct_refs.len() <= 1 {
        return;
    }
    for (idx, sample_ref) in distinct_refs
        .iter()
        .take(MAX_SAMPLER_CLIP_ZONES)
        .enumerate()
    {
        let Some(dec) = decode_sample_by_ref(compiled, sample_ref, project_root) else {
            continue;
        };
        let slot = SAMPLER_CLIP_ZONE_BASE_NOTE.saturating_add(idx as u8);
        let frames = dec.data.len() / dec.channels.max(1);
        let dur_secs = (frames as f64) / f64::from(dec.sample_rate.max(1.0));
        if let Err(err) = audio_driver.send_graph_command(AudioCommand::SendNodeMessage(
            node_id,
            GraphMessage::LoadSample {
                note: slot,
                data: dec.data,
                sample_rate: Some(dec.sample_rate),
                channels: Some(dec.channels),
                note_range: Some((slot, slot)),
                velocity_range: None,
                base_bpm: Some(compiled.bpm as f32),
                layer: 0,
            },
        )) {
            tracing::debug!("Failed loading per-clip sampler zone {slot} on {node_id:?}: {err}");
        }
        seq.clip_zone_slots.insert(
            (node_id, sample_ref.clone()),
            (Some(slot), dur_secs, dec.sample_rate),
        );
    }
}

/// Uploads `compiled.sample_buffers` and disk-backed samples (`LoadSample` / `SetSlices`) to `audio_driver`.
pub(super) fn upload_compiled_sample_buffers(
    seq: &mut NativeScheduledSequence,
    compiled: &CompiledGraph,
    name_to_id: &HashMap<String, NodeId>,
    project_root: Option<&Path>,
    audio_driver: &RealtimeAudioDriver,
    force_reload: bool,
) {
    for (node_name, cfg) in &compiled.nodes {
        let canonical = resolve_canonical_module(&cfg.module_type);
        if !is_sample_backed_module(&canonical) {
            continue;
        }
        let Some(&node_id) = name_to_id.get(node_name) else {
            continue;
        };
        let Some(decoded) = decode_disk_or_bank_sample(compiled, node_name, cfg, project_root)
        else {
            continue;
        };
        let frames = decoded.data.len() / decoded.channels.max(1);
        let (root_note, slices_opt) = compute_sampler_slices(cfg, frames, &decoded.explicit_slices);
        let event_clip_count = compiled
            .events
            .iter()
            .filter(|e| e.target_id == *node_name && e.params.contains_key("sample"))
            .count();
        let signature = (
            format!(
                "{}#r{root_note}#s{}#c{event_clip_count}",
                decoded.key,
                slices_opt.as_ref().map_or(0, Vec::len)
            ),
            decoded.data.len(),
        );
        if !force_reload && seq.uploaded_samples.get(&node_id) == Some(&signature) {
            continue;
        }
        seq.clip_zone_slots.retain(|(id, _), _| *id != node_id);
        let dur_secs = (frames as f64) / f64::from(decoded.sample_rate.max(1.0));
        step_locks::record_sampler_duration_secs(node_id, dur_secs);

        if let Err(err) = audio_driver.send_graph_command(AudioCommand::SendNodeMessage(
            node_id,
            GraphMessage::LoadSample {
                note: root_note,
                data: Arc::clone(&decoded.data),
                sample_rate: Some(decoded.sample_rate),
                channels: Some(decoded.channels),
                note_range: Some((0, 127)),
                velocity_range: None,
                base_bpm: Some(compiled.bpm as f32),
                layer: 0,
            },
        )) {
            tracing::debug!("Failed to send GraphMessage::LoadSample to {node_id:?}: {err}");
        }
        let fallback_ev_ref = compiled.events.iter().find_map(|ev| {
            if ev.target_id == *node_name
                && let Some(serde_json::Value::String(s)) = ev.params.get("sample")
            {
                Some(s.as_str())
            } else {
                None
            }
        });
        let primary_sample_str = match cfg.params.get("sample") {
            Some(serde_json::Value::String(s)) => Some(s.as_str()),
            _ => fallback_ev_ref,
        };
        if let Some(primary_ref) = primary_sample_str
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
        {
            seq.clip_zone_slots.insert(
                (node_id, primary_ref),
                (None, dur_secs, decoded.sample_rate),
            );
        }
        if matches!(canonical.as_str(), MODULE_SAMPLER | MODULE_AUDIO_CLIP) && slices_opt.is_none()
        {
            upload_per_clip_sampler_zones(
                seq,
                compiled,
                node_name,
                node_id,
                project_root,
                audio_driver,
            );
        }
        if let Some(slices) = slices_opt
            && let Err(err) = audio_driver.send_graph_command(AudioCommand::SendNodeMessage(
                node_id,
                GraphMessage::SetSlices { slices },
            ))
        {
            tracing::debug!("Failed to send GraphMessage::SetSlices to {node_id:?}: {err}");
        }
        seq.uploaded_samples.insert(node_id, signature);
    }
}

/// Synchronizes `MetronomeClickGenerator` enabled & gain state from `StudioCore` and `CompiledGraph`.
pub(super) fn sync_metronome_to_driver(
    studio_core: &StudioCore,
    compiled: Option<&CompiledGraph>,
    audio_driver: &RealtimeAudioDriver,
) {
    let mut enabled = studio_core.state().transport.metronome_enabled;
    let mut gain_db = studio_core.state().transport.metronome_volume_db;

    if let Some(graph) = compiled {
        for master_key in [NODE_MASTER, "master"] {
            if let Some(master_cfg) = graph.nodes.get(master_key) {
                if let Some(val) = master_cfg.params.get("metronome_enabled") {
                    if let Some(b) = val.as_bool() {
                        enabled = b;
                    } else if let Some(n) = val.as_f64() {
                        enabled = n >= 0.5;
                    }
                }
                if let Some(vol) = master_cfg
                    .params
                    .get("metronome_volume_db")
                    .and_then(serde_json::Value::as_f64)
                {
                    gain_db = vol as f32;
                }
            }
        }
    }

    if let Err(err) = audio_driver.send_command(RealtimeAudioCommand::SetMetronomeEnabled(enabled))
    {
        tracing::debug!("Failed to sync metronome enabled to audio driver: {err}");
    }
    if let Err(err) = audio_driver.send_command(RealtimeAudioCommand::SetMetronomeGainDb(gain_db)) {
        tracing::debug!("Failed to sync metronome gain_db to audio driver: {err}");
    }
}

fn parse_event_midi_note_exact(val: &serde_json::Value) -> Option<(u8, f32)> {
    if let Some(s) = val.as_str() {
        return Some(tonalang::theory::parse_note(s).map_or_else(
            || {
                let d = tonalang::theory::parse_drum_or_fallback(s);
                (d, f32::from(d))
            },
            |n| (n.midi.round().clamp(0.0, 127.0) as u8, n.midi as f32),
        ));
    }
    val.as_f64()
        .map(|n| (n.round().clamp(0.0, 127.0) as u8, n as f32))
        .or_else(|| {
            val.as_u64()
                .map(|n| (n.min(127) as u8, f32::from(n.min(127) as u8)))
        })
}

fn extract_event_notes_exact(
    ev: &ScheduledEvent,
    compiled: Option<&CompiledGraph>,
    fallback: u8,
) -> Vec<(u8, f32)> {
    let tuning_st = compiled.map_or(0.0_f32, |g| {
        let a4 = g.tuning_a4_hz();
        if (a4 - 440.0).abs() <= 1e-6 || a4 <= 0.0 {
            0.0
        } else {
            (12.0 * (a4 / 440.0).log2()) as f32
        }
    });
    if let Some(arr) = ev
        .params
        .get(EVENT_PARAM_NOTES)
        .and_then(serde_json::Value::as_array)
    {
        let notes: Vec<(u8, f32)> = arr
            .iter()
            .filter_map(parse_event_midi_note_exact)
            .map(|(u, ex)| (u, ex + tuning_st))
            .collect();
        if !notes.is_empty() {
            return notes;
        }
    }
    let (mut base_u8, mut exact_f32) = ev
        .params
        .get(PARAM_NOTE)
        .and_then(parse_event_midi_note_exact)
        .unwrap_or_else(|| (fallback, f32::from(fallback)));
    if base_u8 == 36
        && let Some(n) = compiled.and_then(|g| g.nodes.get(&ev.target_id))
        && resolve_canonical_module(&n.module_type) == MODULE_DRUM_MACHINE
        && let Some(d) = n
            .params
            .get(PARAM_TYPE)
            .and_then(serde_json::Value::as_str)
            .and_then(tonalang::theory::drum_voice_note)
    {
        (base_u8, exact_f32) = (d, f32::from(d));
    } else {
        exact_f32 += tuning_st;
    }
    vec![(base_u8, exact_f32)]
}

fn send_automated_param_if_changed(
    seq: &mut NativeScheduledSequence,
    target_id: &str,
    param_name: &str,
    raw_value: f64,
    audio_driver: &RealtimeAudioDriver,
) {
    let Some(&target_node_id) = seq.name_to_id.get(target_id) else {
        return;
    };
    let mod_type = seq
        .node_types
        .get(target_id)
        .map_or(MODULE_POLY_SYNTH, String::as_str);
    let resolved = resolve_parameter_name(mod_type, param_name);
    let norm_val = normalize_parameter_value(mod_type, &resolved, raw_value) as f32;
    let changed = seq
        .applied_params
        .insert((target_node_id, resolved.clone()), norm_val)
        .is_none_or(|prev| (prev - norm_val).abs() > PARAM_DIFF_EPSILON);
    if changed
        && let Err(err) = audio_driver.send_graph_command(AudioCommand::UpdateParam(
            target_node_id,
            Cow::Owned(resolved),
            norm_val,
        ))
    {
        tracing::debug!("Failed to update automated param on {target_node_id:?}: {err}");
    }
}

/// Evaluates active [`AutomationCurve`] ramps and MPE [`ActiveNoteGlide`] pitch-bend trajectories at `beat`.
pub(super) fn evaluate_continuous_curves_and_glides(
    seq: &mut NativeScheduledSequence,
    beat: f64,
    audio_driver: &RealtimeAudioDriver,
) {
    let curve_updates: Vec<(String, String, f64)> = seq
        .automations
        .iter()
        .filter(|curve: &&AutomationCurve| curve.drives_at(beat))
        .map(|curve| {
            (
                curve.target_id.clone(),
                curve.parameter.clone(),
                f64::from(curve.value_at_beat(beat)),
            )
        })
        .collect();
    for (target_id, parameter, val) in curve_updates {
        send_automated_param_if_changed(seq, &target_id, &parameter, val, audio_driver);
    }

    for glide in &mut seq.active_glides {
        if glide.completed || beat < glide.start_beat {
            continue;
        }
        let progress = if glide.end_beat > glide.start_beat + 1e-6 {
            ((beat - glide.start_beat) / (glide.end_beat - glide.start_beat)).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        let cur_midi = glide.from_midi + (glide.to_midi - glide.from_midi) * progress;
        let bend =
            ((cur_midi - glide.base_midi) / MPE_DEFAULT_BEND_RANGE_SEMITONES).clamp(-1.0, 1.0);
        if let Err(err) = audio_driver.send_graph_command(AudioCommand::InjectMidi(
            glide.node_id,
            vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::PitchBend {
                    channel: glide.channel,
                    value: bend,
                },
            }],
        )) {
            tracing::debug!(
                "Failed to send PitchBend glide on {:?}: {err}",
                glide.node_id
            );
        }
        if beat >= glide.end_beat {
            glide.completed = true;
        }
    }
    seq.active_glides.retain(|g| !g.completed);
}

pub(super) fn dispatch_note_on_or_chord(
    seq: &mut NativeScheduledSequence,
    ev: &ScheduledEvent,
    target_node_id: NodeId,
    canonical: &str,
    seek_elapsed_beats: f64,
    audio_driver: &RealtimeAudioDriver,
) {
    let is_drum = canonical == MODULE_DRUM_MACHINE;
    let has_per_voice_clip_env =
        tonalang::runtime::AudioRuntime::event_uses_per_voice_clip_env(canonical, ev);
    let is_unpitched_audio_clip = matches!(canonical, MODULE_SAMPLER | MODULE_AUDIO_CLIP)
        && !ev.params.contains_key("slice_index");
    let clip_zone = is_unpitched_audio_clip
        .then(|| {
            ev.params
                .get("sample")
                .and_then(serde_json::Value::as_str)
                .and_then(|s| {
                    let key = (target_node_id, s.trim().to_ascii_lowercase());
                    seq.clip_zone_slots.get(&key).copied()
                })
        })
        .flatten();
    let default_note = if is_unpitched_audio_clip {
        SAMPLER_MELODIC_ROOT_NOTE
    } else {
        36
    };
    let notes = extract_event_notes_exact(ev, seq.last_compiled_graph.as_ref(), default_note);
    let first_midi = notes.first().map_or(36, |&(u, _)| u);
    if !has_per_voice_clip_env {
        apply_event_step_locks_and_restores(
            seq,
            (ev, target_node_id, canonical, first_midi),
            audio_driver,
        );
    }
    let velocity = ev
        .params
        .get(PARAM_VELOCITY)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.85) as f32;
    let timbre_opt = ev
        .params
        .get(PARAM_TIMBRE)
        .and_then(serde_json::Value::as_f64);
    let pressure_opt = ev
        .params
        .get(PARAM_PRESSURE)
        .and_then(serde_json::Value::as_f64);
    let song_bpm = seq.last_compiled_graph.as_ref().map_or(120.0, |g| g.bpm);
    let driver_sr = (audio_driver.sample_rate() as f32).max(8_000.0);
    let clip_meta = clip_zone.map(|(_, dur_secs, sr)| (dur_secs, sr));
    let mut midi_events = Vec::with_capacity(notes.len() * 4);
    for (note, exact_midi) in notes {
        let trigger_note = clip_zone.and_then(|(slot, _, _)| slot).unwrap_or(note);
        let channel = if is_drum {
            0
        } else {
            seq.mpe_allocator.allocate_channel(
                node_id_key(target_node_id),
                trigger_note,
                ev.time_in_beats,
            )
        };
        if has_per_voice_clip_env {
            let staged =
                tonalang::runtime::AudioRuntime::stage_sampler_clip_voice_params(
                    ev,
                    channel,
                    seq.last_compiled_graph.as_ref(),
                    (song_bpm, driver_sr, seek_elapsed_beats),
                    clip_meta,
                    |name, val| {
                        if let Err(err) = audio_driver.send_graph_command(
                            AudioCommand::UpdateParam(target_node_id, Cow::Borrowed(name), val),
                        ) {
                            tracing::debug!("Failed staging native clip param {name}: {err}");
                        }
                    },
                );
            if !staged {
                continue;
            }
        }
        midi_events.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel,
                note: trigger_note,
                velocity,
            },
        });
        if !is_drum && !has_per_voice_clip_env {
            let value = resolve_mpe_pitch_bend_norm(ev, canonical, note, exact_midi);
            midi_events.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::PitchBend { channel, value },
            });
        }
        if let Some(timbre) = timbre_opt {
            midi_events.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel,
                    controller: MIDI_CC_MPE_TIMBRE,
                    value: timbre.clamp(0.0, 1.0) as f32,
                },
            });
        }
        if let Some(pressure) = pressure_opt {
            midi_events.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ChannelPressure {
                    channel,
                    pressure: pressure.clamp(0.0, 1.0) as f32,
                },
            });
        }
    }
    if !midi_events.is_empty()
        && let Err(err) =
            audio_driver.send_graph_command(AudioCommand::InjectMidi(target_node_id, midi_events))
    {
        tracing::debug!("Failed to inject NoteOn into {target_node_id:?}: {err}");
    }
}

fn dispatch_note_glide_event(
    seq: &mut NativeScheduledSequence,
    ev: &ScheduledEvent,
    target_node_id: NodeId,
    audio_driver: &RealtimeAudioDriver,
) {
    let num_param = |key: &str| {
        ev.params.get(key).and_then(|v| {
            v.as_f64().or_else(|| {
                v.as_str()
                    .and_then(tonalang::theory::parse_note)
                    .map(|n| n.midi)
            })
        })
    };
    let from_midi = num_param(PARAM_FROM)
        .or_else(|| num_param("from_note"))
        .or_else(|| num_param(PARAM_NOTE))
        .unwrap_or(60.0) as f32;
    let to_midi = num_param(PARAM_TO)
        .or_else(|| num_param("target_note"))
        .or_else(|| num_param(PARAM_NOTE))
        .unwrap_or_else(|| f64::from(from_midi)) as f32;
    let start_beat = num_param(PARAM_START_BEAT).unwrap_or(ev.time_in_beats);
    let end_beat = num_param(PARAM_END_BEAT).unwrap_or(start_beat + 0.25);
    let (from_u8, to_u8) = (
        from_midi.round().clamp(0.0, 127.0) as u8,
        to_midi.round().clamp(0.0, 127.0) as u8,
    );
    let (channel, base_midi) = if let Some(ex) = seq
        .active_glides
        .iter()
        .rev()
        .find(|g| g.node_id == target_node_id && (g.to_midi - from_midi).abs() < 0.5)
    {
        (ex.channel, ex.base_midi)
    } else if let Some((ch, base)) =
        seq.mpe_allocator
            .update_note(node_id_key(target_node_id), Some(from_u8), to_u8)
    {
        (ch, f32::from(base))
    } else {
        (1, from_midi)
    };
    let value = ((from_midi - base_midi) / MPE_DEFAULT_BEND_RANGE_SEMITONES).clamp(-1.0, 1.0);
    if let Err(err) = audio_driver.send_graph_command(AudioCommand::InjectMidi(
        target_node_id,
        vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::PitchBend { channel, value },
        }],
    )) {
        tracing::debug!("Failed to inject initial NoteGlide PitchBend: {err}");
    }
    seq.active_glides
        .retain(|g| !(g.node_id == target_node_id && g.channel == channel));
    seq.active_glides.push(ActiveNoteGlide {
        node_id: target_node_id,
        channel,
        base_midi,
        from_midi,
        to_midi,
        start_beat,
        end_beat,
        completed: false,
    });
}

fn dispatch_note_off_event(
    seq: &mut NativeScheduledSequence,
    ev: &ScheduledEvent,
    target_node_id: NodeId,
    is_drum: bool,
    audio_driver: &RealtimeAudioDriver,
) {
    let zone_note = ev
        .params
        .get("sample")
        .and_then(serde_json::Value::as_str)
        .and_then(|s| {
            seq.clip_zone_slots
                .get(&(target_node_id, s.trim().to_ascii_lowercase()))
        })
        .and_then(|&(slot, _, _)| slot);
    let notes = extract_event_notes_exact(ev, seq.last_compiled_graph.as_ref(), 60);
    let mut midi_events = Vec::with_capacity(notes.len());
    for (note, _) in notes {
        let lookup_note = zone_note.unwrap_or(note);
        let (channel, release_note) = if is_drum {
            (0, lookup_note)
        } else if let Some((ch, base)) = seq
            .mpe_allocator
            .release_channel(node_id_key(target_node_id), lookup_note)
        {
            seq.active_glides
                .retain(|g| !(g.node_id == target_node_id && g.channel == ch));
            (ch, base)
        } else {
            (0, lookup_note)
        };
        midi_events.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel,
                note: release_note,
                velocity: 0.0,
            },
        });
    }
    if let Err(err) =
        audio_driver.send_graph_command(AudioCommand::InjectMidi(target_node_id, midi_events))
    {
        tracing::debug!("Failed to inject NoteOff into {target_node_id:?}: {err}");
    }
}

/// Dispatches all scheduled `NoteOn`, `NoteGlide`, `NoteOff`, `ChordOff`, and instant `Automate`
/// events in `(from_beat, to_beat]` to `audio_driver`.
pub(super) fn dispatch_events_in_window(
    seq: &mut NativeScheduledSequence,
    from_beat: f64,
    to_beat: f64,
    audio_driver: &RealtimeAudioDriver,
) {
    if to_beat <= from_beat {
        return;
    }
    let window_events: Vec<ScheduledEvent> = seq
        .events
        .iter()
        .filter(|ev| ev.time_in_beats > from_beat && ev.time_in_beats <= to_beat)
        .cloned()
        .collect();

    for ev in &window_events {
        let Some(&target_node_id) = seq.name_to_id.get(&ev.target_id) else {
            continue;
        };
        let canonical = seq
            .node_types
            .get(&ev.target_id)
            .cloned()
            .unwrap_or_else(|| String::from(MODULE_POLY_SYNTH));
        let is_drum = canonical == MODULE_DRUM_MACHINE;
        match ev.event_type.as_str() {
            EVENT_NOTE_ON
            | tonalang::evaluator::constants::EVENT_PLAY_CHORD
            | tonalang::evaluator::constants::METHOD_CHORDS => {
                dispatch_note_on_or_chord(seq, ev, target_node_id, &canonical, 0.0, audio_driver);
            }
            EVENT_NOTE_GLIDE => dispatch_note_glide_event(seq, ev, target_node_id, audio_driver),
            EVENT_NOTE_OFF | EVENT_CHORD_OFF => {
                dispatch_note_off_event(seq, ev, target_node_id, is_drum, audio_driver);
            }
            EVENT_AUTOMATE => {
                let is_ramped = ev.params.contains_key(PARAM_START_BEAT)
                    && ev.params.contains_key(PARAM_END_BEAT)
                    && ev.params.get(PARAM_START_BEAT) != ev.params.get(PARAM_END_BEAT);
                if !is_ramped
                    && let Some(p_name) = ev
                        .params
                        .get(PARAM_PARAMETER)
                        .and_then(serde_json::Value::as_str)
                    && let Some(raw_val) = ev
                        .params
                        .get(PARAM_TO)
                        .or_else(|| ev.params.get(PARAM_FROM))
                        .and_then(serde_json::Value::as_f64)
                {
                    send_automated_param_if_changed(
                        seq,
                        &ev.target_id,
                        p_name,
                        raw_val,
                        audio_driver,
                    );
                }
            }
            _ => {}
        }
    }
    evaluate_continuous_curves_and_glides(seq, to_beat, audio_driver);
}

#[cfg(test)]
mod tests;
