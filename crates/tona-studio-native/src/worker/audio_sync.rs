//! Real-time audio driver synchronization, scheduled sequence playback, and
//! fast-path live intent forwarding for `tona_studio_native`.

use std::{borrow::Cow, cell::RefCell, collections::HashMap, path::Path, sync::Arc};

use audio_engine::{
    AudioCommand, NodeId, RealtimeAudioDriver,
    events::{MidiEvent, TimedMidiEvent},
    persistence::SerializedWire,
    routing::{TrackAudibilitySpec, compute_effective_track_audibility_with_transitions},
};
use tona_studio_core::{StudioCore, StudioState};
use tona_studio_protocol::intent::StudioIntent;
use tonalang::{
    audio_engine_bridge::{
        create_plugin_audio_module, module_registry, normalize_parameter_value,
        resolve_canonical_module, resolve_parameter_name,
    },
    evaluator::routing_graph::is_generator_module,
    lens::module_param_for_id,
    types::constants as vs_const,
};
use tracing::warn;

use super::{
    calibration_tone::{
        CalibrationTestToneControl, CalibrationTestToneNode, calibration_tone_node_id,
    },
    plan_sync::{NativePlanSync, TrackedNodeMeta, with_thread_plan_sync},
};

/// Seconds per minute (`60.0`).
pub(super) const SECONDS_PER_MINUTE: f64 = 60.0;

/// Minimum floating-point delta required before re-sending an `UpdateParam` command.
pub(super) const PARAM_DIFF_EPSILON: f32 = 1e-6;

/// Linear gain corresponding to muted state (`0.0`).
const MUTED_LINEAR_GAIN: f32 = 0.0;

/// Virtual sink device name used when running headless without hardware audio.
pub(super) const HEADLESS_VIRTUAL_SINK_NAME: &str = "Headless Virtual Audio Sink";

/// Special device identifier representing the system default audio device.
pub(super) const DEFAULT_DEVICE_ID: &str = "default";

/// Diagnostic severity level indicating a compilation error.
const SEVERITY_ERROR: &str = "error";
/// Track type labels treated as solo-safe buses.
const TRACK_TYPE_MASTER: &str = "master";
const TRACK_TYPE_RETURN: &str = "return";
const TRACK_TYPE_AUX: &str = "aux";
/// Minimum send gain in dB considered an active audio routing edge.
const SEND_AUDIBLE_THRESHOLD_DB: f32 = -89.9;
/// MIDI CC 123 (All Notes Off) sent to tracks that transition from audible to muted.
const MIDI_CC_ALL_NOTES_OFF: u8 = 123;

#[derive(Debug, Default)]
pub(super) struct NativeScheduledSequence {
    pub(super) events: Vec<tonalang::types::ScheduledEvent>,
    pub(super) automations: Vec<tonalang::runtime::types::AutomationCurve>,
    pub(super) active_glides: Vec<tonalang::runtime::events::ActiveNoteGlide>,
    pub(super) mpe_allocator: tonalang::runtime::mpe_allocator::MpeChannelAllocator,
    pub(super) name_to_id: HashMap<String, NodeId>,
    pub(super) node_types: HashMap<String, String>,
    pub(super) applied_params: HashMap<(NodeId, String), f32>,
    pub(super) applied_bypass: HashMap<NodeId, bool>,
    pub(super) last_track_audibility: HashMap<tona_studio_protocol::ids::TrackId, bool>,
    pub(super) uploaded_samples: HashMap<NodeId, (String, usize)>,
    pub(super) clip_zone_slots: HashMap<(NodeId, String), (Option<u8>, f64, f32)>,
    pub(super) last_modulations: Vec<audio_engine::graph::patch::ModulationBinding>,
    pub(super) last_compiled_graph: Option<tonalang::types::CompiledGraph>,
    pub(super) last_wires: Vec<SerializedWire>,
    pub(super) metered_track_names: Vec<String>,
    pub(super) active_span_index: tonalang::types::ActiveSourceSpanIndex,
    pub(super) loop_length_beats: f64,
    pub(super) accumulated_beat: f64,
    pub(super) last_playhead_sample: Option<u64>,
    pub(super) last_dispatched_beat: f64,
    pub(super) graph_compile_count: u64,
    pub(super) calibration_node_spawned: bool,
}

impl NativeScheduledSequence {
    fn clear_for_reset(&mut self) {
        self.applied_params.clear();
        self.applied_bypass.clear();
        self.uploaded_samples.clear();
        self.clip_zone_slots.clear();
        self.active_glides.clear();
        self.mpe_allocator.reset();
        self.last_modulations.clear();
        self.last_compiled_graph = None;
        self.last_wires.clear();
        self.metered_track_names.clear();
    }

    fn clear_node_caches(&mut self, node_id: &NodeId) {
        self.applied_params.retain(|(id, _), _| id != node_id);
        self.applied_bypass.remove(node_id);
        self.uploaded_samples.remove(node_id);
        self.clip_zone_slots.retain(|(id, _), _| id != node_id);
    }
}

thread_local! {
    /// Tracks currently spawned DSP `NodeId`s on the active `RealtimeAudioDriver`.
    pub(super) static ACTIVE_GRAPH_NODES: RefCell<Vec<NodeId>> = const { RefCell::new(Vec::new()) };
    /// Cached scheduled musical and automation events for continuous 60 Hz playback dispatch.
    pub(super) static SCHEDULED_SEQUENCE: RefCell<NativeScheduledSequence> = RefCell::new(NativeScheduledSequence::default());
}

pub(super) use super::audio_prefs::{
    AudioPreferencesPayload, apply_discovered_hardware_audio, apply_preferences_update,
};

fn send_graph_cmd(audio_driver: &RealtimeAudioDriver, cmd: AudioCommand, context: &str) -> bool {
    match audio_driver.send_graph_command(cmd) {
        Ok(()) => true,
        Err(err) => {
            tracing::debug!("Failed to {context}: {err}");
            false
        }
    }
}

fn spawn_calibration_node_if_needed(
    audio_driver: &RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) -> bool {
    if SCHEDULED_SEQUENCE.with(|cell| cell.borrow().calibration_node_spawned) {
        return true;
    }
    let cal_id = calibration_tone_node_id();
    let cal_node = Box::new(CalibrationTestToneNode::new(
        Arc::clone(calibration_control),
        f64::from(audio_driver.sample_rate()),
    ));
    let cal_meta = TrackedNodeMeta::from_node(cal_id, cal_node.as_ref());
    if !send_graph_cmd(
        audio_driver,
        AudioCommand::SpawnNode(cal_id, cal_node),
        "spawn calibration tone node",
    ) {
        return false;
    }
    with_thread_plan_sync(|ps| {
        ps.record_spawn(cal_meta);
    });
    SCHEDULED_SEQUENCE.with(|cell| cell.borrow_mut().calibration_node_spawned = true);
    true
}

pub(super) fn ensure_calibration_node_mounted(
    audio_driver: &RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    if SCHEDULED_SEQUENCE.with(|cell| cell.borrow().calibration_node_spawned)
        || !spawn_calibration_node_if_needed(audio_driver, calibration_control)
    {
        return;
    }
    let cal_id = calibration_tone_node_id();
    if with_thread_plan_sync(|ps| ps.compile_and_apply(audio_driver, &[], Some(cal_id), &[])) {
        return;
    }
    let node_ids = vec![cal_id];
    let defs = vec![(cal_id, CalibrationTestToneNode::node_definition())];
    match audio_engine::persistence::compile_topology(&node_ids, &[], &defs) {
        Ok((wires, execution_order)) => {
            send_graph_cmd(
                audio_driver,
                AudioCommand::UpdateTopology {
                    wires,
                    execution_order,
                    definitions: defs,
                    modulations: Vec::new(),
                },
                "update standalone calibration topology",
            );
            send_graph_cmd(
                audio_driver,
                AudioCommand::SetMasterOutput(Some(cal_id)),
                "set standalone calibration master output",
            );
        }
        Err(err) => warn!("Failed to compile standalone calibration topology: {err}"),
    }
}

/// Resolves the specific DSP [`NodeId`] and canonical module name for `device_id` on `track`
/// by walking the track's inline audio chain in `seq.last_compiled_graph` (matching the `n`-th
/// occurrence of the device's canonical module along `[root_generator, stage_1, stage_2, ...]`),
/// so effect parameters and bypass toggles never overwrite the root synth generator.
pub(super) fn resolve_device_node_id_in_sequence(
    seq: &NativeScheduledSequence,
    track: &tona_studio_core::TrackState,
    device_id: tona_studio_protocol::ids::DeviceId,
) -> Option<(NodeId, String)> {
    let dev_idx = track.devices.iter().position(|d| d.id == device_id)?;
    let device = &track.devices[dev_idx];
    let canonical_mod = resolve_canonical_module(&device.device_type);
    let occurrence = track.devices[..dev_idx]
        .iter()
        .filter(|d| resolve_canonical_module(&d.device_type) == canonical_mod)
        .count();

    if let Some(&explicit_id) = seq
        .name_to_id
        .get(&device.device_type)
        .or_else(|| seq.name_to_id.get(&device.device_type.to_ascii_lowercase()))
        && (!device.device_type.eq_ignore_ascii_case(&track.name) || dev_idx == 0)
    {
        return Some((explicit_id, canonical_mod));
    }

    if let Some(ref compiled) = seq.last_compiled_graph {
        let root_id = tonalang::evaluator::routing_graph::find_root_generator(
            &track.name,
            &compiled.nodes,
            &compiled.connections,
        );
        let mut chain_nodes: Vec<String> = Vec::new();
        let mut current = root_id;
        let mut visited = std::collections::HashSet::new();
        while visited.insert(current.clone()) {
            if compiled.nodes.contains_key(&current) {
                chain_nodes.push(current.clone());
            }
            let next_opt = compiled
                .connections
                .iter()
                .find(|c| {
                    c.source_id == current
                        && !c.is_modulation
                        && c.target_param.is_none()
                        && !vs_const::is_terminal_node(&c.target_id)
                        && !c.target_id.contains("_send_")
                        && !c.target_id.ends_with("_strip")
                })
                .map(|c| c.target_id.clone());
            if let Some(next_id) = next_opt {
                current = next_id;
            } else {
                break;
            }
        }

        if let Some(matched_name) = chain_nodes
            .iter()
            .filter(|n| {
                compiled
                    .nodes
                    .get(*n)
                    .is_some_and(|cfg| resolve_canonical_module(&cfg.module_type) == canonical_mod)
            })
            .nth(occurrence)
            && let Some(&node_id) = seq.name_to_id.get(matched_name)
        {
            return Some((node_id, canonical_mod));
        }

        let first_is_gen = track
            .devices
            .first()
            .is_some_and(|d| is_generator_module(&resolve_canonical_module(&d.device_type)));
        let chain_idx = if first_is_gen { dev_idx } else { dev_idx + 1 };
        if let Some(slot_name) = chain_nodes.get(chain_idx)
            && let Some(&node_id) = seq.name_to_id.get(slot_name)
        {
            let slot_mod = seq
                .node_types
                .get(slot_name)
                .cloned()
                .unwrap_or(canonical_mod);
            return Some((node_id, slot_mod));
        }
    }

    let prefix = format!("{}_", track.name);
    if let Some((matched_name, _)) = seq
        .node_types
        .iter()
        .filter(|(name, m)| {
            *m == &canonical_mod
                && (*name == &track.name || name.starts_with(&prefix))
                && !name.ends_with("_strip")
        })
        .nth(occurrence)
        && let Some(&node_id) = seq.name_to_id.get(matched_name)
    {
        return Some((node_id, canonical_mod));
    }

    is_generator_module(&canonical_mod)
        .then(|| seq.name_to_id.get(&track.name).copied())
        .flatten()
        .map(|id| (id, canonical_mod))
}

fn apply_live_device_param(
    track: &tona_studio_core::TrackState,
    device_id: tona_studio_protocol::ids::DeviceId,
    param_id: tona_studio_protocol::ids::ParamId,
    raw_value: f64,
    audio_driver: &RealtimeAudioDriver,
) -> bool {
    SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        let Some((node_id, canonical_mod)) =
            resolve_device_node_id_in_sequence(&seq, track, device_id)
        else {
            return false;
        };
        match module_param_for_id(&canonical_mod, param_id) {
            Ok(param_schema) => {
                send_resolved_node_param(
                    &mut seq,
                    node_id,
                    &canonical_mod,
                    &param_schema.name,
                    raw_value,
                    audio_driver,
                );
                true
            }
            Err(err) => {
                tracing::debug!(
                    "Live device param schema lookup notice for {canonical_mod} {param_id:?}: {err}"
                );
                false
            }
        }
    })
}

/// Fast-path direct parameter & bypass forwarding for live studio intents (`SetDeviceParam`,
/// `ResetDeviceParam`, `ToggleDeviceBypass`, `SetTrackVolumeDb`, `SetTrackPan`,
/// `ToggleTrackMute`, `ToggleTrackSolo`) without requiring full `.tona` recompilation.
/// Returns `true` when the active graph already contained the target node(s) and updated them in-place.
pub(super) fn apply_live_intent_to_driver(
    state: &StudioState,
    intent: &StudioIntent,
    audio_driver: &RealtimeAudioDriver,
) -> bool {
    match intent {
        StudioIntent::SetDeviceParam {
            track_id,
            device_id,
            param_id,
            value,
        } => state.find_track(*track_id).is_some_and(|track| {
            apply_live_device_param(
                track,
                *device_id,
                *param_id,
                f64::from(*value),
                audio_driver,
            )
        }),
        StudioIntent::ResetDeviceParam {
            track_id,
            device_id,
            param_id,
        } => state.find_track(*track_id).is_some_and(|track| {
            let Some(device) = track.devices.iter().find(|d| d.id == *device_id) else {
                return false;
            };
            let default_val = device.default_params.get(param_id).copied().unwrap_or(0.0);
            apply_live_device_param(
                track,
                *device_id,
                *param_id,
                f64::from(default_val),
                audio_driver,
            )
        }),
        StudioIntent::ToggleDeviceBypass {
            track_id,
            device_id,
        } => state.find_track(*track_id).is_some_and(|track| {
            let Some(device) = track.devices.iter().find(|d| d.id == *device_id) else {
                return false;
            };
            SCHEDULED_SEQUENCE.with(|cell| {
                let mut seq = cell.borrow_mut();
                let Some((node_id, _)) =
                    resolve_device_node_id_in_sequence(&seq, track, *device_id)
                else {
                    return false;
                };
                seq.applied_bypass.insert(node_id, device.bypassed);
                if send_graph_cmd(
                    audio_driver,
                    AudioCommand::SetNodeBypass(node_id, device.bypassed),
                    "set live bypass",
                ) {
                    with_thread_plan_sync(|ps| ps.record_bypass(node_id, device.bypassed));
                }
                true
            })
        }),
        StudioIntent::SetTrackVolumeDb { track_id, .. }
        | StudioIntent::ToggleTrackMute { track_id }
        | StudioIntent::ToggleTrackSolo { track_id } => {
            sync_live_mixer_gains_to_driver(state, Some(*track_id), audio_driver)
        }
        StudioIntent::SetTrackPan { track_id, pan } => {
            state.find_track(*track_id).is_some_and(|t| {
                send_live_track_or_device_param(
                    &t.name,
                    vs_const::MODULE_POLY_SYNTH,
                    vs_const::PARAM_PAN,
                    f64::from(pan.0),
                    audio_driver,
                )
            })
        }
        _ => false,
    }
}

fn is_return_or_aux_track(track: &tona_studio_core::TrackState) -> bool {
    track.track_type.eq_ignore_ascii_case(TRACK_TYPE_RETURN)
        || track.track_type.eq_ignore_ascii_case(TRACK_TYPE_AUX)
        || tona_studio_core::intents::mixer::is_internal_return_bus_name(&track.name)
}

fn sync_live_mixer_gains_to_driver(
    state: &StudioState,
    changed_track_id: Option<tona_studio_protocol::ids::TrackId>,
    audio_driver: &RealtimeAudioDriver,
) -> bool {
    let return_indices: Vec<usize> = state
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| is_return_or_aux_track(t))
        .map(|(idx, _)| idx)
        .collect();

    let (summary, prev_audible) = SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        let specs = build_mixer_audibility_specs(state, &seq, &return_indices);
        let prev: Vec<bool> = specs.iter().map(|s| s.was_audible).collect();
        let summary = compute_effective_track_audibility_with_transitions(&specs);
        for (track, res) in state.tracks.iter().zip(&summary.results) {
            seq.last_track_audibility.insert(track.id, res.audible);
        }
        for &muted_idx in &summary.newly_muted_tracks {
            if let Some(track) = state.tracks.get(muted_idx)
                && let Some(&node_id) = seq.name_to_id.get(&track.name)
            {
                let cc = TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ControlChange {
                        channel: 0,
                        controller: MIDI_CC_ALL_NOTES_OFF,
                        value: 0.0,
                    },
                };
                send_graph_cmd(
                    audio_driver,
                    AudioCommand::InjectMidi(node_id, vec![cc]),
                    "emit All-Notes-Off",
                );
            }
        }
        (summary, prev)
    });

    let mut updated_any = false;
    for ((track, res), &was_audible) in state.tracks.iter().zip(&summary.results).zip(&prev_audible)
    {
        if was_audible == res.audible
            && !res.newly_muted
            && changed_track_id.is_some_and(|id| id != track.id)
        {
            continue;
        }
        let gain = if res.audible {
            audio_engine::fast_math::db_to_linear(track.volume.0)
        } else {
            MUTED_LINEAR_GAIN
        };
        updated_any |= send_live_track_or_device_param(
            &track.name,
            vs_const::MODULE_AMPLIFIER,
            vs_const::PARAM_GAIN,
            f64::from(gain),
            audio_driver,
        );
    }
    updated_any
}

fn build_mixer_audibility_specs(
    state: &StudioState,
    seq: &NativeScheduledSequence,
    return_indices: &[usize],
) -> Vec<TrackAudibilitySpec> {
    let mut specs: Vec<TrackAudibilitySpec> = state
        .tracks
        .iter()
        .enumerate()
        .map(|(idx, track)| TrackAudibilitySpec {
            track_id: idx,
            muted: track.muted,
            soloed: track.soloed,
            solo_safe: track.track_type.eq_ignore_ascii_case(TRACK_TYPE_MASTER)
                || track.name.eq_ignore_ascii_case(TRACK_TYPE_MASTER)
                || is_return_or_aux_track(track),
            was_audible: seq
                .last_track_audibility
                .get(&track.id)
                .copied()
                .unwrap_or(!track.muted),
            parent_group: None,
            downstream_targets: track
                .sends
                .iter()
                .enumerate()
                .filter_map(|(slot, db)| {
                    (db.0 > SEND_AUDIBLE_THRESHOLD_DB)
                        .then(|| return_indices.get(slot).copied())
                        .flatten()
                        .filter(|&ret| ret != idx)
                })
                .collect(),
        })
        .collect();
    if let Some(ref compiled) = seq.last_compiled_graph {
        let find_idx = |name: &str| {
            state.tracks.iter().position(|t| {
                name.eq_ignore_ascii_case(&t.name)
                    || name
                        .strip_prefix(t.name.as_str())
                        .is_some_and(|r| r.starts_with('_'))
            })
        };
        for conn in &compiled.connections {
            if !conn.is_modulation
                && conn.target_param.is_none()
                && let (Some(src), Some(dst)) =
                    (find_idx(&conn.source_id), find_idx(&conn.target_id))
                && src != dst
                && !specs[src].downstream_targets.contains(&dst)
            {
                specs[src].downstream_targets.push(dst);
            }
        }
    }
    specs
}

fn send_resolved_node_param(
    seq: &mut NativeScheduledSequence,
    node_id: NodeId,
    module_type: &str,
    param_name: &str,
    raw_value: f64,
    audio_driver: &RealtimeAudioDriver,
) {
    let resolved_name = resolve_parameter_name(module_type, param_name);
    let normalized_val = normalize_parameter_value(module_type, &resolved_name, raw_value) as f32;
    seq.applied_params
        .insert((node_id, resolved_name.clone()), normalized_val);
    send_graph_cmd(
        audio_driver,
        AudioCommand::UpdateParam(node_id, Cow::Owned(resolved_name), normalized_val),
        "send live UpdateParam",
    );
}

fn send_live_track_or_device_param(
    track_name: &str,
    module_type: &str,
    param_name: &str,
    raw_value: f64,
    audio_driver: &RealtimeAudioDriver,
) -> bool {
    SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        let strip_name = format!("{track_name}_strip");
        let target_node_id =
            if param_name == vs_const::PARAM_GAIN || param_name == vs_const::PARAM_PAN {
                seq.name_to_id
                    .get(&strip_name)
                    .or_else(|| seq.name_to_id.get(track_name))
                    .copied()
            } else {
                seq.name_to_id.get(track_name).copied()
            };
        let Some(node_id) = target_node_id else {
            return false;
        };
        send_resolved_node_param(
            &mut seq,
            node_id,
            module_type,
            param_name,
            raw_value,
            audio_driver,
        );
        true
    })
}

/// Compares two slices of [`audio_engine::persistence::SerializedWire`] for structural equality.
fn serialized_wires_differ(
    a: &[audio_engine::persistence::SerializedWire],
    b: &[audio_engine::persistence::SerializedWire],
) -> bool {
    a.len() != b.len()
        || a.iter().zip(b).any(|(wa, wb)| {
            wa.source_node != wb.source_node
                || wa.source_port != wb.source_port
                || wa.target_node != wb.target_node
                || wa.target_port != wb.target_port
        })
}

/// Compiles the workspace `code_text` via [`tonalang::compile`] (or
/// [`tonalang::compile_with_base_dir`] when `project_root` is attached) and hot-swaps the
/// live [`RealtimeAudioDriver`] DSP graph topology (`SpawnNode`, `UpdateParam`,
/// `UpdateTopology`, `SetMasterOutput`, and initial `InjectMidi` note events) (`M1.1`).
pub(super) fn sync_compiled_graph_to_driver(
    studio_core: &StudioCore,
    project_root: Option<&Path>,
    audio_driver: &RealtimeAudioDriver,
    reset_driver_nodes: bool,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    if reset_driver_nodes {
        with_thread_plan_sync(NativePlanSync::reset_for_fresh_driver);
        SCHEDULED_SEQUENCE.with(|cell| {
            cell.borrow_mut().calibration_node_spawned = false;
        });
    }

    let code = studio_core.state().code_text.trim();
    if code.is_empty() {
        if reset_driver_nodes && calibration_control.is_enabled() {
            ensure_calibration_node_mounted(audio_driver, calibration_control);
        }
        return;
    }

    let fallback_parent = Path::new(&studio_core.state().active_file)
        .parent()
        .filter(|p| !p.as_os_str().is_empty() && p.is_dir());
    let ws_subdir = project_root
        .map(|root| root.join("workspace"))
        .filter(|p| p.is_dir());
    let base_dir = ws_subdir.as_deref().or(project_root).or(fallback_parent);
    let compiled_res = super::missing_policy::compile_native_driver_source(
        code,
        base_dir,
        &studio_core.state().workspace_files,
    );
    if compiled_res
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
    {
        return;
    }
    let Some(mut compiled) = compiled_res.graph else {
        return;
    };
    tonalang::runtime::mixer_ext::annotate_graph_with_source_mix_extensions(&mut compiled, code);
    let mix_ext_specs =
        tonalang::runtime::mixer_ext::prepare_native_graph_mix_extensions(&mut compiled);
    let mix_ext_by_name: HashMap<&str, &tonalang::runtime::mixer_ext::PreparedMixExtSpec> =
        mix_ext_specs
            .iter()
            .map(|spec| (spec.node_name.as_str(), spec))
            .collect();

    if let Err(err) = audio_driver.set_bpm(compiled.bpm) {
        tracing::debug!("Failed to sync compiled BPM to audio driver: {err}");
    }

    let (raw_serialized, raw_name_to_id) =
        tonalang::audio_engine_bridge::compile_to_serialized_graph(&compiled);
    let (serialized, name_to_id) = if reset_driver_nodes {
        (raw_serialized, raw_name_to_id)
    } else {
        SCHEDULED_SEQUENCE.with(|cell| {
            let seq = cell.borrow();
            let old_name_to_id = seq
                .name_to_id
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            tonalang::runtime::wire_crossfade::remap_persisted_node_ids(
                raw_serialized,
                raw_name_to_id,
                &old_name_to_id,
                seq.last_compiled_graph.as_ref(),
                &seq.last_wires,
            )
        })
    };
    let id_to_name: HashMap<NodeId, &str> = name_to_id
        .iter()
        .map(|(name, id)| (*id, name.as_str()))
        .collect();
    let mut ordered_nodes: Vec<_> = serialized.nodes.iter().collect();
    ordered_nodes.sort_by(|(a, _), (b, _)| {
        id_to_name
            .get(*a)
            .cmp(&id_to_name.get(*b))
            .then_with(|| a.cmp(b))
    });

    let existing_active_nodes: Vec<NodeId> = ACTIVE_GRAPH_NODES.with(|cell| cell.borrow().clone());
    let node_ids: Vec<NodeId> = ordered_nodes.iter().map(|(id, _)| **id).collect();
    let wires_changed = SCHEDULED_SEQUENCE
        .with(|cell| serialized_wires_differ(&cell.borrow().last_wires, &serialized.wires));
    let topology_changed = reset_driver_nodes || node_ids != existing_active_nodes || wires_changed;
    let mut def_slice = if topology_changed {
        Vec::with_capacity(ordered_nodes.len() + 1)
    } else {
        Vec::new()
    };

    if reset_driver_nodes {
        SCHEDULED_SEQUENCE.with(|cell| cell.borrow_mut().clear_for_reset());
    } else {
        for old_id in existing_active_nodes
            .iter()
            .filter(|id| !node_ids.contains(id))
        {
            SCHEDULED_SEQUENCE.with(|seq_cell| seq_cell.borrow_mut().clear_node_caches(old_id));
            if send_graph_cmd(
                audio_driver,
                AudioCommand::DespawnNode(*old_id),
                "despawn retired node",
            ) {
                with_thread_plan_sync(|ps| ps.record_despawn(*old_id));
            }
        }
    }

    let registry = module_registry();
    let vst3_search_path = &studio_core.state().preferences.device.vst3_search_path;

    for (node_id, s_node) in ordered_nodes {
        let should_spawn = reset_driver_nodes || !existing_active_nodes.contains(node_id);
        let node_name_opt = id_to_name.get(node_id).copied();
        let mix_ext_spec = node_name_opt.and_then(|n| mix_ext_by_name.get(n)).copied();
        let raw_plugin_path = node_name_opt
            .and_then(|n| compiled.nodes.get(n))
            .and_then(|cfg| match cfg.params.get(vs_const::PARAM_PLUGIN_PATH) {
                Some(serde_json::Value::String(s)) => Some(s.as_str()),
                _ => None,
            });
        let resolved_plugin_path = super::audio_prefs::resolve_plugin_path_with_search_dirs(
            raw_plugin_path,
            vst3_search_path,
        );
        let plugin_path = resolved_plugin_path.as_deref();

        if should_spawn {
            let node = if let Some(spec) = mix_ext_spec {
                tonalang::runtime::mixer_ext::create_track_mix_ext_node(
                    spec.inverted,
                    spec.stereo_width,
                )
            } else {
                create_plugin_audio_module(&s_node.module_type, plugin_path)
            };
            let node_meta = TrackedNodeMeta::from_node(*node_id, node.as_ref());
            if topology_changed {
                def_slice.push((*node_id, node_meta.definition.clone()));
            }
            if send_graph_cmd(
                audio_driver,
                AudioCommand::SpawnNode(*node_id, node),
                "spawn node",
            ) {
                with_thread_plan_sync(|ps| {
                    ps.record_spawn(node_meta);
                });
            }
            SCHEDULED_SEQUENCE.with(|cell| cell.borrow_mut().clear_node_caches(node_id));
        } else if topology_changed {
            let def = if let Some(spec) = mix_ext_spec {
                tonalang::runtime::mixer_ext::create_track_mix_ext_node(
                    spec.inverted,
                    spec.stereo_width,
                )
                .definition()
            } else {
                registry
                    .get_node_definition(&s_node.module_type)
                    .unwrap_or_else(|| {
                        create_plugin_audio_module(&s_node.module_type, plugin_path).definition()
                    })
            };
            def_slice.push((*node_id, def));
        }

        if let Some(spec) = mix_ext_spec {
            let inv_val = if spec.inverted { 1.0_f32 } else { 0.0_f32 };
            SCHEDULED_SEQUENCE.with(|cell| {
                let mut seq = cell.borrow_mut();
                for (p_name, p_val) in [
                    (tonalang::runtime::mixer_ext::PARAM_INVERT_PHASE, inv_val),
                    (
                        tonalang::runtime::mixer_ext::PARAM_STEREO_WIDTH,
                        spec.stereo_width,
                    ),
                ] {
                    let key = (*node_id, String::from(p_name));
                    if seq
                        .applied_params
                        .insert(key, p_val)
                        .is_none_or(|prev| (prev - p_val).abs() > PARAM_DIFF_EPSILON)
                    {
                        send_graph_cmd(
                            audio_driver,
                            AudioCommand::UpdateParam(*node_id, Cow::Borrowed(p_name), p_val),
                            "update mix_ext param",
                        );
                    }
                }
            });
            continue;
        }

        let mut ordered_params: Vec<_> = s_node.parameters.iter().collect();
        ordered_params.sort_by_key(|(name, _)| *name);
        SCHEDULED_SEQUENCE.with(|cell| {
            let mut seq = cell.borrow_mut();
            for (param_name, param_val) in ordered_params {
                if param_name == vs_const::PARAM_BYPASS {
                    let bypassed = *param_val >= 0.5;
                    if seq
                        .applied_bypass
                        .insert(*node_id, bypassed)
                        .is_none_or(|p| p != bypassed)
                        && send_graph_cmd(
                            audio_driver,
                            AudioCommand::SetNodeBypass(*node_id, bypassed),
                            "set bypass",
                        )
                    {
                        with_thread_plan_sync(|ps| ps.record_bypass(*node_id, bypassed));
                    }
                }
                let resolved_name = resolve_parameter_name(&s_node.module_type, param_name);
                let normalized_val = normalize_parameter_value(
                    &s_node.module_type,
                    &resolved_name,
                    f64::from(*param_val),
                ) as f32;
                let key = (*node_id, resolved_name.clone());
                if seq
                    .applied_params
                    .insert(key, normalized_val)
                    .is_none_or(|p| (p - normalized_val).abs() > PARAM_DIFF_EPSILON)
                {
                    send_graph_cmd(
                        audio_driver,
                        AudioCommand::UpdateParam(
                            *node_id,
                            Cow::Owned(resolved_name),
                            normalized_val,
                        ),
                        "update param",
                    );
                }
            }
        });
    }

    let std_name_to_id: HashMap<String, NodeId> =
        name_to_id.iter().map(|(k, v)| (k.clone(), *v)).collect();

    let (metered_track_names, metered_node_ids) = register_metered_track_outputs(
        studio_core,
        &compiled,
        &std_name_to_id,
        audio_driver,
        topology_changed,
    );

    if topology_changed {
        let cal_id = calibration_tone_node_id();
        let _mounted = spawn_calibration_node_if_needed(audio_driver, calibration_control);

        let master_id = std_name_to_id
            .get(vs_const::NODE_MASTER)
            .copied()
            .or_else(|| node_ids.first().copied());
        let master_out_port = master_id.and_then(|mid| {
            def_slice
                .iter()
                .find(|(id, _)| *id == mid)
                .and_then(|(_, def)| def.outputs.first().map(|p| p.name.clone()))
        });

        def_slice.push((cal_id, CalibrationTestToneNode::node_definition()));
        let mut topo_node_ids = Vec::with_capacity(node_ids.len() + 1);
        topo_node_ids.extend_from_slice(&node_ids);
        topo_node_ids.push(cal_id);

        let modulations = super::sequence_playback::build_topology_modulations(
            &compiled,
            &std_name_to_id,
            &def_slice,
        );
        let mut valid_wires =
            super::sequence_playback::filter_valid_wires(&serialized.wires, &def_slice);
        if let (Some(mid), Some(out_port)) = (master_id, master_out_port) {
            valid_wires.push(SerializedWire {
                source_node: mid,
                source_port: out_port,
                target_node: cal_id,
                target_port: String::from("In"),
            });
        }
        SCHEDULED_SEQUENCE.with(|cell| cell.borrow_mut().last_modulations.clone_from(&modulations));
        let applied_off_rt_plan = modulations.is_empty()
            && with_thread_plan_sync(|ps| {
                ps.compile_and_apply(audio_driver, &valid_wires, Some(cal_id), &metered_node_ids)
            });
        if !applied_off_rt_plan {
            match audio_engine::persistence::compile_topology(
                &topo_node_ids,
                &valid_wires,
                &def_slice,
            ) {
                Ok((wires, execution_order)) => {
                    send_graph_cmd(
                        audio_driver,
                        AudioCommand::UpdateTopology {
                            wires,
                            execution_order,
                            definitions: def_slice,
                            modulations,
                        },
                        "update topology on audio driver",
                    );
                }
                Err(err) => warn!("Failed to compile topology for audio driver: {err}"),
            }
            send_graph_cmd(
                audio_driver,
                AudioCommand::SetMasterOutput(Some(cal_id)),
                "set master output on audio driver",
            );
        }
    }

    super::sequence_playback::sync_metronome_to_driver(studio_core, Some(&compiled), audio_driver);

    let node_types: HashMap<String, String> = compiled
        .nodes
        .iter()
        .map(|(n, cfg)| (n.clone(), resolve_canonical_module(&cfg.module_type)))
        .collect();
    let effective_sample_root = project_root.or(fallback_parent);
    SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        super::sequence_playback::upload_compiled_sample_buffers(
            &mut seq,
            &compiled,
            &std_name_to_id,
            effective_sample_root,
            audio_driver,
            reset_driver_nodes,
        );
        let mut expanded = tonalang::runtime::types::expand_note_events(&compiled.events);
        expanded.sort_by(|a, b| {
            a.time_in_beats
                .partial_cmp(&b.time_in_beats)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut automations: Vec<tonalang::runtime::types::AutomationCurve> = compiled
            .events
            .iter()
            .filter_map(tonalang::runtime::types::parse_automation_event)
            .collect();
        tonalang::runtime::types::mark_superseded_automations(&mut automations);
        seq.active_span_index = compiled.build_active_source_span_index();
        seq.events = expanded;
        seq.automations = automations;
        seq.name_to_id = std_name_to_id;
        seq.node_types = node_types;
        seq.loop_length_beats = compiled.loop_length_beats.max(4.0);
        seq.last_compiled_graph = Some(compiled);
        seq.last_wires = serialized.wires;
        seq.metered_track_names = metered_track_names;
        seq.graph_compile_count = seq.graph_compile_count.saturating_add(1);
        if reset_driver_nodes && studio_core.state().transport.is_playing {
            super::sequence_playback::dispatch_events_in_window(
                &mut seq,
                -1e-6,
                0.25,
                audio_driver,
            );
            seq.last_dispatched_beat = 0.25;
        }
    });

    ACTIVE_GRAPH_NODES.with(|cell| {
        *cell.borrow_mut() = node_ids;
    });
}

fn push_metered_slot(
    track_names: &mut Vec<String>,
    node_ids: &mut Vec<NodeId>,
    audio_driver: &RealtimeAudioDriver,
    topology_changed: bool,
    name: String,
    out_node_id: NodeId,
) {
    let slot_idx = track_names.len();
    track_names.push(name);
    node_ids.push(out_node_id);
    if topology_changed {
        let r = audio_engine::commands::TrackRoutingData {
            track_id: slot_idx,
            input: None,
            output_node: Some(out_node_id),
            output_routing: None,
            first_fx_node: None,
            sends: None,
        };
        send_graph_cmd(
            audio_driver,
            AudioCommand::UpdateTrackRouting(Box::new(r)),
            "register metered track",
        );
    }
}

fn register_metered_track_outputs(
    studio_core: &StudioCore,
    compiled: &tonalang::types::CompiledGraph,
    std_name_to_id: &HashMap<String, NodeId>,
    audio_driver: &RealtimeAudioDriver,
    topology_changed: bool,
) -> (Vec<String>, Vec<NodeId>) {
    let mut track_names = Vec::new();
    let mut node_ids = Vec::new();

    for track in studio_core
        .state()
        .tracks
        .iter()
        .filter(|t| !t.name.eq_ignore_ascii_case(TRACK_TYPE_MASTER))
        .take(audio_engine::telemetry::DEFAULT_ENGINE_TELEMETRY_TRACKS)
    {
        if let Some(&id) = std_name_to_id
            .get(&format!("{}_strip", track.name))
            .or_else(|| std_name_to_id.get(&track.name))
        {
            push_metered_slot(
                &mut track_names,
                &mut node_ids,
                audio_driver,
                topology_changed,
                track.name.clone(),
                id,
            );
        }
    }
    if track_names.is_empty() {
        let mut gens: Vec<&String> = compiled
            .nodes
            .iter()
            .filter(|(n, c)| {
                !vs_const::is_terminal_node(n)
                    && !n.ends_with("_strip")
                    && is_generator_module(&resolve_canonical_module(&c.module_type))
            })
            .map(|(n, _)| n)
            .collect();
        gens.sort();
        for g in gens
            .into_iter()
            .take(audio_engine::telemetry::DEFAULT_ENGINE_TELEMETRY_TRACKS)
        {
            if let Some(&id) = std_name_to_id
                .get(&format!("{g}_strip"))
                .or_else(|| std_name_to_id.get(g))
            {
                push_metered_slot(
                    &mut track_names,
                    &mut node_ids,
                    audio_driver,
                    topology_changed,
                    g.clone(),
                    id,
                );
            }
        }
    }
    (track_names, node_ids)
}

/// Dispatches all scheduled `NoteOn`, `NoteGlide`, `NoteOff`, `ChordOff`, and `Automate` events in
/// `(from_beat, to_beat]` to the live `RealtimeAudioDriver`.
pub(super) fn dispatch_events_in_window(
    seq: &mut NativeScheduledSequence,
    from_beat: f64,
    to_beat: f64,
    audio_driver: &RealtimeAudioDriver,
) {
    super::sequence_playback::dispatch_events_in_window(seq, from_beat, to_beat, audio_driver);
}

#[cfg(test)]
mod plan_sync_tests {
    use audio_engine::RealtimeAudioConfig;

    use super::*;
    use crate::worker::plan_sync::shutdown_thread_plan_sync;

    const TEST_BLOCK_SAMPLES: usize = 512 * 2;
    const TEST_BLOCKS: usize = 12;

    fn render_manual_peak(driver: &mut RealtimeAudioDriver) -> f32 {
        let mut block = [0.0_f32; TEST_BLOCK_SAMPLES];
        let mut peak = 0.0_f32;
        for _ in 0..TEST_BLOCKS {
            assert!(driver.process_manual_block(&mut block));
            for &s in &block {
                assert!(s.is_finite(), "non-finite sample from compiled plan: {s}");
                peak = peak.max(s.abs());
            }
        }
        peak
    }

    #[test]
    fn test_native_plan_sync_background_plan_builder_applies_plan_and_renders_clean_audio() {
        let mut core = StudioCore::new();
        core.state_mut().code_text = String::from(
            r#"bpm: 128
kick = Drum(#kick, gain: 0.8)
lead = PolySynth(waveform: #saw, gain: 0.5).reverb(mix: 0.25)
kick [X _ X _]
lead [C4 E4 G4 C5]
"#,
        );
        core.state_mut().transport.is_playing = true;
        let cal = Arc::new(CalibrationTestToneControl::new());
        let mut driver = RealtimeAudioDriver::new_manual(RealtimeAudioConfig::default());
        driver.play().expect("start manual playback");

        let (bg0, ap0) = with_thread_plan_sync(|ps| ps.stats());
        sync_compiled_graph_to_driver(&core, None, &driver, true, &cal);
        assert_eq!(with_thread_plan_sync(|ps| ps.stats()), (bg0 + 1, ap0 + 1));
        assert!(render_manual_peak(&mut driver) > 1.0e-3);

        // Hot topology mutation: retire `kick`, add `bass` + compressor -> dense-slot reuse.
        core.state_mut().code_text = String::from(
            r#"bpm: 128
bass = PolySynth(waveform: #saw, gain: 0.6).compress(ratio: 4)
lead = PolySynth(waveform: #saw, gain: 0.5)
bass [C2 C2 G2 C2]
lead [C4 E4 G4 C5]
"#,
        );
        sync_compiled_graph_to_driver(&core, None, &driver, false, &cal);
        assert_eq!(with_thread_plan_sync(|ps| ps.stats()), (bg0 + 2, ap0 + 2));
        SCHEDULED_SEQUENCE
            .with(|c| dispatch_events_in_window(&mut c.borrow_mut(), -1e-6, 1.0, &driver));
        assert!(render_manual_peak(&mut driver) > 1.0e-3);

        let mut fb = NativePlanSync::from_builder(None);
        let cid = calibration_tone_node_id();
        let cnode = Box::new(CalibrationTestToneNode::new(Arc::clone(&cal), 44_100.0));
        fb.record_spawn(TrackedNodeMeta::from_node(cid, cnode.as_ref()));
        let snap = fb.extract_snapshot(&[], Some(cid), &[]).expect("snapshot");
        assert_eq!(snap.0.plan_generation, 1);
        assert!(fb.compile_plan(snap).expect("plan").verify().is_ok());
        shutdown_thread_plan_sync();
    }
}
