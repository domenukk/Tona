//! Native live generator/FX parameter routing (`is_generator_priority_param` parity with
//! `tonband_wasm`) and dedicated non-mutating Browser Preview voice mounting (`M41.10b`).

use std::{
    borrow::Cow,
    collections::BTreeMap,
    path::Path,
    sync::{Arc, OnceLock},
};

use audio_engine::{
    AudioCommand, NodeId, RealtimeAudioDriver, persistence::SerializedWire,
    telemetry::TELEMETRY_SILENCE_FLOOR_DB,
};
use tonalang::{
    audio_engine_bridge::{
        create_plugin_audio_module, module_registry, normalize_parameter_value,
        resolve_parameter_name,
    },
    evaluator::routing_graph::{find_root_generator, is_generator_module},
    types::constants::{
        MODULE_AUDIO_CLIP, MODULE_DRUM_MACHINE, MODULE_MIXER, MODULE_POLY_SYNTH, MODULE_SAMPLER,
        NODE_MASTER,
    },
};

use super::{
    super::{
        audio_sync::{
            ACTIVE_GRAPH_NODES, NativeScheduledSequence, SCHEDULED_SEQUENCE,
            ensure_calibration_node_mounted,
        },
        calibration_tone::{
            CalibrationTestToneControl, CalibrationTestToneNode, calibration_tone_node_id,
        },
        sequence_playback::{build_topology_modulations, filter_valid_wires},
    },
    NativeLiveAuditionAndMeters,
};

const SRC_SUFFIX: &str = "_src";
const FILTER_SUFFIX: &str = "_filter";
const STRIP_SUFFIX: &str = "_strip";
const FADER_SUFFIX: &str = "_fader";
const PHASE_SUFFIX: &str = "_phase";
const SEND_INFIX: &str = "_send_";
const PREFADER_SEND_INFIX: &str = "_prefader_send_";
const FX_INFIX: &str = "_fx_";
const KHZ_UNIT_THRESHOLD: f64 = 20.0;
const HZ_PER_KHZ: f64 = 1_000.0;
const DRUM_PREVIEW_MIDI_CHANNEL: u8 = 9;

const PARAM_CUTOFF: &str = "cutoff";
const PARAM_RESONANCE: &str = "resonance";
const PARAM_DRIVE: &str = "drive";
const PARAM_HPF_CUTOFF: &str = "hpf_cutoff";
const PARAM_LPF_CUTOFF: &str = "lpf_cutoff";
const PARAM_ATTACK: &str = "attack";
const PARAM_DECAY: &str = "decay";
const PARAM_SUSTAIN: &str = "sustain";
const PARAM_RELEASE: &str = "release";
const PARAM_PITCH: &str = "pitch";
const PARAM_PITCH_BEND: &str = "pitch_bend";
const PARAM_DETUNE: &str = "detune";
const PARAM_OSC_DETUNE: &str = "osc_detune";
const PARAM_UNISON: &str = "unison";
const PARAM_SUB: &str = "sub";
const PARAM_MORPH: &str = "morph";
const PARAM_WAVETABLE_POS: &str = "wavetable_pos";
const PARAM_INDEX: &str = "index";
const PARAM_RATIO: &str = "ratio";
const PARAM_OP1_RATIO: &str = "op1_ratio";
const PARAM_OP1_LEVEL: &str = "op1_level";
const PARAM_WAVEFORM: &str = "waveform";
const PARAM_OSC_MIX: &str = "osc_mix";
const PARAM_TIMBRE: &str = "timbre";
const PARAM_COLOR: &str = "color";
const PARAM_SLOP: &str = "slop";
const PARAM_GLIDE: &str = "glide";
const PARAM_FILTER_ENV_AMOUNT: &str = "filter_env_amount";

fn preview_drum_node_id() -> NodeId {
    static ID: OnceLock<NodeId> = OnceLock::new();
    *ID.get_or_init(NodeId::new)
}

fn preview_poly_node_id() -> NodeId {
    static ID: OnceLock<NodeId> = OnceLock::new();
    *ID.get_or_init(NodeId::new)
}

fn preview_fm_node_id() -> NodeId {
    static ID: OnceLock<NodeId> = OnceLock::new();
    *ID.get_or_init(NodeId::new)
}

fn preview_bus_node_id() -> NodeId {
    static ID: OnceLock<NodeId> = OnceLock::new();
    *ID.get_or_init(NodeId::new)
}

#[inline]
pub(super) fn is_generator_priority_param(resolved_param: &str) -> bool {
    matches!(
        resolved_param,
        PARAM_CUTOFF
            | PARAM_RESONANCE
            | PARAM_DRIVE
            | PARAM_HPF_CUTOFF
            | PARAM_LPF_CUTOFF
            | PARAM_ATTACK
            | PARAM_DECAY
            | PARAM_SUSTAIN
            | PARAM_RELEASE
            | PARAM_PITCH
            | PARAM_PITCH_BEND
            | PARAM_DETUNE
            | PARAM_OSC_DETUNE
            | PARAM_UNISON
            | PARAM_SUB
            | PARAM_MORPH
            | PARAM_WAVETABLE_POS
            | PARAM_INDEX
            | PARAM_RATIO
            | PARAM_OP1_RATIO
            | PARAM_OP1_LEVEL
            | PARAM_WAVEFORM
            | PARAM_OSC_MIX
            | PARAM_TIMBRE
            | PARAM_COLOR
            | PARAM_SLOP
            | PARAM_GLIDE
            | PARAM_FILTER_ENV_AMOUNT
    )
}

#[inline]
fn normalize_live_cutoff_domain_value(resolved_param: &str, raw_value: f64) -> f64 {
    if matches!(
        resolved_param,
        PARAM_CUTOFF | PARAM_HPF_CUTOFF | PARAM_LPF_CUTOFF
    ) && raw_value > 0.0
        && raw_value < KHZ_UNIT_THRESHOLD
    {
        raw_value * HZ_PER_KHZ
    } else {
        raw_value
    }
}

fn is_plain_waveform_hint(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "" | "saw" | "sawtooth" | "sine" | "square" | "triangle" | "tri" | "pulse"
    )
}

fn resolve_named_track_generator_node(
    seq: &NativeScheduledSequence,
    raw_hint: &str,
) -> Option<NodeId> {
    let trimmed = raw_hint.trim();
    if trimmed.is_empty() {
        return None;
    }
    let no_prefix = trimmed.strip_prefix("track_").unwrap_or(trimmed);
    let stripped = no_prefix.strip_suffix(SRC_SUFFIX).unwrap_or(no_prefix);
    let matched_name = [trimmed, stripped]
        .into_iter()
        .find(|cand| !cand.ends_with(STRIP_SUFFIX) && seq.name_to_id.contains_key(*cand))
        .or_else(|| {
            seq.name_to_id
                .keys()
                .find(|k| {
                    !k.ends_with(STRIP_SUFFIX)
                        && (k.eq_ignore_ascii_case(trimmed) || k.eq_ignore_ascii_case(stripped))
                })
                .map(String::as_str)
        })?;
    if seq
        .node_types
        .get(matched_name)
        .is_some_and(|m| is_generator_module(m))
    {
        return seq.name_to_id.get(matched_name).copied();
    }
    if let Some(&src_id) = seq.name_to_id.get(&format!("{matched_name}{SRC_SUFFIX}")) {
        return Some(src_id);
    }
    if let Some(ref compiled) = seq.last_compiled_graph {
        let root_name = find_root_generator(matched_name, &compiled.nodes, &compiled.connections);
        if let Some(&root_id) = seq.name_to_id.get(&root_name) {
            return Some(root_id);
        }
    }
    seq.name_to_id.get(matched_name).copied()
}

pub(super) fn resolve_target_generator_node(
    seq: &NativeScheduledSequence,
    instrument_hint: Option<&str>,
    prefer_sampler: bool,
) -> Option<NodeId> {
    if let Some(hint) = instrument_hint.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(exact) = resolve_named_track_generator_node(seq, hint) {
            return Some(exact);
        }
        if !is_plain_waveform_hint(hint) && !prefer_sampler {
            return None;
        }
    }
    if prefer_sampler
        && let Some((name, _)) = seq.node_types.iter().find(|(k, m)| {
            !k.ends_with(STRIP_SUFFIX) && matches!(m.as_str(), MODULE_SAMPLER | MODULE_AUDIO_CLIP)
        })
        && let Some(&nid) = seq.name_to_id.get(name)
    {
        return Some(nid);
    }
    seq.node_types
        .iter()
        .find(|(k, m)| {
            !k.ends_with(STRIP_SUFFIX) && is_generator_module(m) && *m != MODULE_DRUM_MACHINE
        })
        .or_else(|| {
            seq.node_types
                .iter()
                .find(|(k, m)| !k.ends_with(STRIP_SUFFIX) && is_generator_module(m))
        })
        .and_then(|(k, _)| seq.name_to_id.get(k).copied())
}

pub(super) fn ensure_native_preview_voices_mounted(
    live_state: &mut NativeLiveAuditionAndMeters,
    audio_driver: &RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    let current_epoch = SCHEDULED_SEQUENCE.with(|c| c.borrow().graph_compile_count);
    if live_state.preview_nodes_spawned
        && live_state.preview_wired_compile_epoch == Some(current_epoch)
    {
        return;
    }
    ensure_calibration_node_mounted(audio_driver, calibration_control);
    let bus_id = preview_bus_node_id();
    let preview_specs = [
        (preview_drum_node_id(), MODULE_DRUM_MACHINE),
        (preview_poly_node_id(), MODULE_POLY_SYNTH),
        (preview_fm_node_id(), "Fm"),
        (bus_id, MODULE_MIXER),
    ];
    for (nid, mod_name) in preview_specs {
        let node = create_plugin_audio_module(mod_name, None);
        if let Err(err) = audio_driver.send_graph_command(AudioCommand::SpawnNode(nid, node)) {
            tracing::debug!("Failed spawning native preview node {mod_name}: {err}");
            return;
        }
    }
    live_state.preview_nodes_spawned = true;
    let registry = module_registry();
    let mut topo_nodes = ACTIVE_GRAPH_NODES.with(|c| c.borrow().clone());
    SCHEDULED_SEQUENCE.with(|c| {
        let seq = c.borrow();
        let master_opt = seq.name_to_id.get(NODE_MASTER).copied();
        let mut defs = Vec::with_capacity(topo_nodes.len() + 5);
        for (name, &nid) in &seq.name_to_id {
            if let Some(m) = seq.node_types.get(name) {
                let def = registry
                    .get_node_definition(m)
                    .unwrap_or_else(|| create_plugin_audio_module(m, None).definition());
                defs.push((nid, def));
            }
        }
        for (nid, mod_name) in preview_specs {
            let def = registry
                .get_node_definition(mod_name)
                .unwrap_or_else(|| create_plugin_audio_module(mod_name, None).definition());
            defs.push((nid, def));
            if !topo_nodes.contains(&nid) {
                topo_nodes.push(nid);
            }
        }
        let cal_id = calibration_tone_node_id();
        let cal_def = CalibrationTestToneNode::node_definition();
        let cal_in_port = cal_def
            .inputs
            .first()
            .map_or_else(|| String::from("In"), |p| p.name.clone());
        defs.push((cal_id, cal_def));
        if !topo_nodes.contains(&cal_id) {
            topo_nodes.push(cal_id);
        }
        let bus_in_ports: Vec<String> =
            defs.iter()
                .find(|(id, _)| *id == bus_id)
                .map_or_else(Vec::new, |(_, d)| {
                    d.inputs
                        .iter()
                        .filter(|p| p.name.starts_with("in"))
                        .map(|p| p.name.clone())
                        .collect()
                });
        let bus_out_port = defs
            .iter()
            .find(|(id, _)| *id == bus_id)
            .and_then(|(_, d)| d.outputs.first().map(|p| p.name.clone()));
        let mut wires = filter_valid_wires(&seq.last_wires, &defs);
        let mut next_bus_slot = 0usize;
        if let Some(master_id) = master_opt
            && let Some(out_port) = defs
                .iter()
                .find(|(id, _)| *id == master_id)
                .and_then(|(_, d)| d.outputs.first().map(|p| p.name.clone()))
            && let Some(in_port) = bus_in_ports.get(next_bus_slot)
        {
            next_bus_slot += 1;
            wires.push(SerializedWire {
                source_node: master_id,
                source_port: out_port,
                target_node: bus_id,
                target_port: in_port.clone(),
            });
        }
        for (src_id, _) in &preview_specs[..3] {
            if let Some(src_out_port) = defs
                .iter()
                .find(|(id, _)| *id == *src_id)
                .and_then(|(_, d)| d.outputs.first().map(|p| p.name.clone()))
                && let Some(in_port) = bus_in_ports.get(next_bus_slot)
            {
                next_bus_slot += 1;
                wires.push(SerializedWire {
                    source_node: *src_id,
                    source_port: src_out_port,
                    target_node: bus_id,
                    target_port: in_port.clone(),
                });
            }
        }
        if let Some(ref out_port) = bus_out_port {
            wires.push(SerializedWire {
                source_node: bus_id,
                source_port: out_port.clone(),
                target_node: cal_id,
                target_port: cal_in_port,
            });
        }
        let modulations = seq.last_compiled_graph.as_ref().map_or_else(Vec::new, |g| {
            build_topology_modulations(g, &seq.name_to_id, &defs)
        });
        match audio_engine::persistence::compile_topology(&topo_nodes, &wires, &defs) {
            Ok((compiled_wires, execution_order)) => {
                match audio_driver.send_graph_command(AudioCommand::UpdateTopology {
                    wires: compiled_wires,
                    execution_order,
                    definitions: defs,
                    modulations,
                }) {
                    Ok(()) => {
                        if let Err(err) = audio_driver
                            .send_graph_command(AudioCommand::SetMasterOutput(Some(cal_id)))
                        {
                            tracing::warn!("Failed setting preview master output: {err}");
                        }
                        live_state.preview_wired_compile_epoch = Some(current_epoch);
                    }
                    Err(err) => tracing::warn!("Failed wiring native preview topology: {err}"),
                }
            }
            Err(err) => tracing::warn!("Failed compiling native preview topology: {err}"),
        }
    });
}

pub(super) fn classify_native_preview_slug(slug: &str, fallback_midi: u8) -> (NodeId, u8, u8) {
    let s = slug.trim().to_ascii_lowercase();
    let is_plugin_clap = s.contains("tonband_clap")
        || s.contains("vibevy_clap")
        || s.contains("clap_plugin")
        || Path::new(&s)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("clap"));
    let drum_note = if !is_plugin_clap && s.contains("clap") {
        Some(39)
    } else if s.contains("open") && (s.contains("hat") || s.contains("hh"))
        || s == "oh"
        || s == "hat_open"
    {
        Some(46)
    } else if s.contains("hat") || s.contains("hh") || s == "ch" {
        Some(42)
    } else if s.contains("snare") || s == "sd" || s.contains("studio_drum_kit") {
        Some(38)
    } else if s.contains("cowbell") || s.contains("rim") {
        Some(56)
    } else if s.contains("cymbal") || s.contains("ride") || s.contains("crash") {
        Some(51)
    } else if s.contains("tom") || s.contains("perc") {
        Some(45)
    } else if s.contains("kick") || s == "bd" || s.contains("drum") || s.contains("kit") {
        Some(36)
    } else {
        None
    };
    if let Some(n) = drum_note {
        return (preview_drum_node_id(), DRUM_PREVIEW_MIDI_CHANNEL, n);
    }
    if s.contains("fm") || s.contains("bell") || s.contains("tine") || s.contains("rhodes") {
        return (preview_fm_node_id(), 0, fallback_midi);
    }
    (preview_poly_node_id(), 0, fallback_midi)
}

fn is_internal_chain_helper_node(name: &str) -> bool {
    name.starts_with('_')
        || name == NODE_MASTER
        || name.ends_with(STRIP_SUFFIX)
        || name.ends_with(FADER_SUFFIX)
        || name.ends_with(PHASE_SUFFIX)
        || name.contains(SEND_INFIX)
        || name.contains(PREFADER_SEND_INFIX)
}

fn collect_track_chain_stages(
    compiled: &tonalang::types::CompiledGraph,
    base_track: &str,
) -> Vec<String> {
    let root_gen = find_root_generator(base_track, &compiled.nodes, &compiled.connections);
    let companion_filter = format!("{root_gen}{FILTER_SUFFIX}");
    let companion_track_filter = format!("{base_track}{FILTER_SUFFIX}");
    let mut cur = root_gen;
    let mut chain = vec![cur.clone()];
    for _ in 0..compiled.nodes.len().max(1) {
        if let Some(edge) = compiled.connections.iter().find(|e| {
            e.source_id == cur
                && !e.is_modulation
                && e.target_param.is_none()
                && e.target_id != NODE_MASTER
                && !e.target_id.contains(SEND_INFIX)
                && !e.target_id.contains(PREFADER_SEND_INFIX)
        }) {
            cur.clone_from(&edge.target_id);
            if cur != companion_filter
                && cur != companion_track_filter
                && !is_internal_chain_helper_node(&cur)
            {
                chain.push(cur.clone());
            }
        } else {
            break;
        }
    }
    chain
}

fn resolve_target_node_for_param(
    seq: &NativeScheduledSequence,
    node_name: &str,
    param_name: &str,
) -> Option<(NodeId, String, String, bool)> {
    let registry = module_registry();
    let stripped = node_name
        .trim()
        .strip_prefix("track_")
        .unwrap_or_else(|| node_name.trim());
    if let Some((base_track, idx_str)) = stripped.rsplit_once(FX_INFIX)
        && let Ok(slot_idx) = idx_str.parse::<usize>()
        && let Some(ref compiled) = seq.last_compiled_graph
    {
        let chain = collect_track_chain_stages(compiled, base_track);
        if let Some(stage) = chain.get(slot_idx)
            && let Some(&nid) = seq.name_to_id.get(stage)
        {
            let canon = seq
                .node_types
                .get(stage)
                .cloned()
                .unwrap_or_else(|| String::from(MODULE_POLY_SYNTH));
            return Some((nid, stage.clone(), canon, slot_idx > 0));
        }
    }

    let is_explicit_filter = stripped.ends_with(FILTER_SUFFIX);
    let base_no_src = stripped.strip_suffix(SRC_SUFFIX);
    let exact_key = seq
        .name_to_id
        .keys()
        .find(|k| k.as_str() == stripped || k.eq_ignore_ascii_case(stripped))
        .or_else(|| {
            base_no_src.and_then(|b| seq.name_to_id.keys().find(|k| k.eq_ignore_ascii_case(b)))
        })
        .cloned()?;
    let found_id = *seq.name_to_id.get(&exact_key)?;
    let found_canon = seq
        .node_types
        .get(&exact_key)
        .cloned()
        .unwrap_or_else(|| String::from(MODULE_POLY_SYNTH));

    if !is_explicit_filter
        && base_no_src.is_none()
        && is_generator_module(&found_canon)
        && let Some(ref compiled) = seq.last_compiled_graph
    {
        let resolved_for_found = resolve_parameter_name(&found_canon, param_name);
        let gen_base = exact_key.strip_suffix(SRC_SUFFIX).unwrap_or(&exact_key);
        let has_companion_filter = seq
            .name_to_id
            .contains_key(&format!("{gen_base}{FILTER_SUFFIX}"));
        let gen_owns = registry
            .get_valid_parameters(&found_canon)
            .iter()
            .any(|p| p == &resolved_for_found)
            || (has_companion_filter
                && matches!(
                    resolved_for_found.as_str(),
                    PARAM_CUTOFF | PARAM_RESONANCE | PARAM_DRIVE | PARAM_HPF_CUTOFF
                ));
        if !gen_owns && !is_generator_priority_param(&resolved_for_found) {
            let chain = collect_track_chain_stages(compiled, &exact_key);
            for fx_stage in chain.iter().skip(1).rev() {
                if let Some(&fx_id) = seq.name_to_id.get(fx_stage)
                    && let Some(fx_canon) = seq.node_types.get(fx_stage)
                {
                    let resolved_fx_p = resolve_parameter_name(fx_canon, param_name);
                    if registry
                        .get_valid_parameters(fx_canon)
                        .iter()
                        .any(|p| p == &resolved_fx_p)
                    {
                        return Some((fx_id, fx_stage.clone(), fx_canon.clone(), true));
                    }
                }
            }
        }
    }

    if !is_explicit_filter
        && (base_no_src.is_some() || !is_generator_module(&found_canon))
        && let Some(gen_id) =
            resolve_named_track_generator_node(seq, base_no_src.unwrap_or(&exact_key))
        && let Some((gen_name, _)) = seq.name_to_id.iter().find(|(_, id)| **id == gen_id)
    {
        let gen_canon = seq
            .node_types
            .get(gen_name)
            .cloned()
            .unwrap_or_else(|| String::from(MODULE_POLY_SYNTH));
        let resolved_for_found = resolve_parameter_name(&found_canon, param_name);
        let cur_owns = registry
            .get_valid_parameters(&found_canon)
            .iter()
            .any(|p| p == &resolved_for_found);
        let resolved_for_gen = resolve_parameter_name(&gen_canon, param_name);
        let gen_base = gen_name.strip_suffix(SRC_SUFFIX).unwrap_or(gen_name);
        let has_companion_filter = seq
            .name_to_id
            .contains_key(&format!("{gen_base}{FILTER_SUFFIX}"));
        let gen_owns = registry
            .get_valid_parameters(&gen_canon)
            .iter()
            .any(|p| p == &resolved_for_gen)
            || (has_companion_filter
                && matches!(
                    resolved_for_gen.as_str(),
                    PARAM_CUTOFF | PARAM_RESONANCE | PARAM_DRIVE | PARAM_HPF_CUTOFF
                ));
        if base_no_src.is_some()
            || (gen_owns && (!cur_owns || is_generator_priority_param(&resolved_for_gen)))
        {
            return Some((gen_id, gen_name.clone(), gen_canon, false));
        }
    }
    Some((found_id, exact_key, found_canon, false))
}

pub(super) fn apply_live_node_parameter_to_driver(
    node_name: &str,
    param_name: &str,
    raw_value: f64,
    audio_driver: &RealtimeAudioDriver,
) {
    SCHEDULED_SEQUENCE.with(|c| {
        let mut seq = c.borrow_mut();
        let Some((node_id, matched_name, canon_mod, is_explicit_fx_slot)) =
            resolve_target_node_for_param(&seq, node_name, param_name)
        else {
            return;
        };
        let resolved_param = resolve_parameter_name(&canon_mod, param_name);
        let scaled = normalize_live_cutoff_domain_value(&resolved_param, raw_value);
        let norm_val = normalize_parameter_value(&canon_mod, &resolved_param, scaled) as f32;
        seq.applied_params
            .insert((node_id, resolved_param.clone()), norm_val);
        if let Err(err) = audio_driver.send_graph_command(AudioCommand::UpdateParam(
            node_id,
            Cow::Owned(resolved_param.clone()),
            norm_val,
        )) {
            tracing::debug!("Failed live UpdateParam on {matched_name}.{resolved_param}: {err}");
        }
        if !is_explicit_fx_slot {
            let base_track = matched_name
                .strip_suffix(SRC_SUFFIX)
                .unwrap_or(&matched_name);
            if matches!(
                resolved_param.as_str(),
                PARAM_CUTOFF | PARAM_RESONANCE | PARAM_DRIVE | PARAM_HPF_CUTOFF
            ) && let Some(&fid) = seq.name_to_id.get(&format!("{base_track}{FILTER_SUFFIX}"))
            {
                seq.applied_params
                    .insert((fid, resolved_param.clone()), norm_val);
                if let Err(err) = audio_driver.send_graph_command(AudioCommand::UpdateParam(
                    fid,
                    Cow::Owned(resolved_param),
                    norm_val,
                )) {
                    tracing::debug!("Failed companion filter UpdateParam on {base_track}: {err}");
                }
            }
        }
    });
}

#[inline]
fn db_to_linear_clamped(db: f32) -> f32 {
    if !db.is_finite() || db <= TELEMETRY_SILENCE_FLOOR_DB {
        0.0
    } else {
        audio_engine::fast_math::db_to_linear(db).clamp(0.0, 4.0)
    }
}

/// Extended master and per-track stereo meter fields published on `RealtimeTelemetry` (`M41.4`).
pub(in crate::worker) struct ExtendedMeterFields {
    pub(in crate::worker) peak_l: Option<f32>,
    pub(in crate::worker) peak_r: Option<f32>,
    pub(in crate::worker) lufs: Option<f32>,
    pub(in crate::worker) track_peaks: BTreeMap<String, [f32; 2]>,
}

/// Extracts `(peak_l, peak_r, lufs, track_peaks)` from the latest `MeterTelemetrySnapshot`.
pub(in crate::worker) fn extract_extended_meter_fields(
    live_state: &mut NativeLiveAuditionAndMeters,
    seq: &NativeScheduledSequence,
    audio_driver: &RealtimeAudioDriver,
) -> ExtendedMeterFields {
    if let Some(fresh) = audio_driver.latest_meter_snapshot() {
        live_state.last_meter_snapshot = Some(fresh);
    }
    let Some(ref meter_snap) = live_state.last_meter_snapshot else {
        return ExtendedMeterFields {
            peak_l: None,
            peak_r: None,
            lufs: None,
            track_peaks: BTreeMap::new(),
        };
    };
    let active_output = audio_driver.is_playing() || meter_snap.decaying_after_stop;
    if !active_output {
        let floor_lufs = if meter_snap.frame.integrated_lufs.is_finite() {
            Some(meter_snap.frame.integrated_lufs)
        } else {
            None
        };
        return ExtendedMeterFields {
            peak_l: Some(0.0),
            peak_r: Some(0.0),
            lufs: floor_lufs,
            track_peaks: BTreeMap::new(),
        };
    }

    let frame = &meter_snap.frame;
    let peak_l = Some(db_to_linear_clamped(frame.master_peak_db[0]));
    let peak_r = Some(db_to_linear_clamped(frame.master_peak_db[1]));
    let lufs = if frame.integrated_lufs.is_finite() && frame.integrated_lufs > -69.5 {
        Some(frame.integrated_lufs)
    } else if frame.short_term_lufs.is_finite() && frame.short_term_lufs > -69.5 {
        Some(frame.short_term_lufs)
    } else if frame.momentary_lufs.is_finite() {
        Some(frame.momentary_lufs)
    } else {
        None
    };

    let mut track_peaks = BTreeMap::new();
    let count = frame.active_track_count.min(frame.track_meters.len());
    for (idx, tm) in frame.track_meters.iter().enumerate().take(count) {
        if let Some(track_name) = seq.metered_track_names.get(idx) {
            let tl = db_to_linear_clamped(tm.stereo_peak_db[0]);
            let tr = db_to_linear_clamped(tm.stereo_peak_db[1]);
            track_peaks.insert(track_name.clone(), [tl, tr]);
        }
    }

    ExtendedMeterFields {
        peak_l,
        peak_r,
        lufs,
        track_peaks,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use audio_engine::{RealtimeAudioConfig, RealtimeAudioDriver};
    use tona_studio_core::StudioCore;

    use super::*;
    use crate::worker::{
        audio_sync::sync_compiled_graph_to_driver, calibration_tone::CalibrationTestToneControl,
        live_audition_and_stop::try_parse_live_audition_request,
    };

    #[test]
    fn bare_fx_chained_track_routes_generator_priority_params_to_src_and_fx_slot_to_fx() {
        let mut core = StudioCore::new();
        core.open_project_baseline(String::from(
            "bpm: 124\nautomix: off\nchords = PolySynth(waveform: #saw, cutoff: 220hz, decay: 0.15).lpf(4200hz).reverb(mix: 0.25)\n#a 1bar {\n    chords [C4]\n}\n",
        ))
        .expect("compile FX-chained script");
        let driver = RealtimeAudioDriver::new_headless(RealtimeAudioConfig::default());
        let cal = Arc::new(CalibrationTestToneControl::new());
        sync_compiled_graph_to_driver(&core, None, &driver, true, &cal);

        SCHEDULED_SEQUENCE.with(|c| {
            let seq = c.borrow();
            let compiled = seq.last_compiled_graph.as_ref().expect("compiled graph");
            let chain = collect_track_chain_stages(compiled, "chords");
            assert_eq!(chain.len(), 3, "expected [generator, lpf, reverb], got {chain:?}");
            let src_id = *seq.name_to_id.get(&chain[0]).expect("root generator node");
            let lpf_id = *seq.name_to_id.get(&chain[1]).expect("intermediate lpf node");
            let rev_id = *seq.name_to_id.get(&chain[2]).expect("tail reverb node");

            let (c_id, _, _, c_fx) =
                resolve_target_node_for_param(&seq, "chords", "cutoff").expect("cutoff target");
            assert_eq!(
                c_id, src_id,
                "bare chords.cutoff must prioritize chords_src"
            );
            assert!(!c_fx);

            let (d_id, _, _, d_fx) =
                resolve_target_node_for_param(&seq, "chords", "decay").expect("decay target");
            assert_eq!(
                d_id, src_id,
                "bare chords.decay must prioritize chords_src over tail reverb.decay"
            );
            assert!(!d_fx);

            let (m_id, _, _, _) =
                resolve_target_node_for_param(&seq, "chords", "mix").expect("mix target");
            assert_eq!(m_id, rev_id, "FX-only mix param must stay on tail reverb");

            let (fx1_id, _, _, fx1_flag) =
                resolve_target_node_for_param(&seq, "chords_fx_1", "cutoff")
                    .expect("chords_fx_1 cutoff target");
            assert_eq!(fx1_id, lpf_id, "explicit chords_fx_1 must target LPF slot");
            assert!(fx1_flag);

            let (fx2_id, fx2_name, fx2_canon, fx2_flag) =
                resolve_target_node_for_param(&seq, "chords_fx_2", "decay")
                    .expect("chords_fx_2 decay target");
            assert_eq!(
                fx2_id,
                rev_id,
                "explicit chords_fx_2 must target Reverb slot: got ({fx2_name}, {fx2_canon}), nodes={:?}, conns={:?}",
                compiled.nodes.keys().collect::<Vec<_>>(),
                compiled.connections
            );
            assert!(fx2_flag);
        });
    }

    #[test]
    fn preview_instrument_parses_into_dedicated_non_colliding_variant() {
        let req = try_parse_live_audition_request(
            br#"{"cmd":"preview_instrument","slug":"polysynth","note":"E3","velocity":0.8,"durationSec":0.4}"#,
        )
        .expect("parse preview_instrument");
        match req {
            super::super::LiveAuditionRequest::PreviewInstrument {
                slug,
                midi_note,
                velocity,
                duration,
            } => {
                assert_eq!(slug, "polysynth");
                assert_eq!(midi_note, 52);
                assert!((velocity - 0.8).abs() < 1e-5);
                assert!((duration.as_secs_f64() - 0.4).abs() < 1e-5);
            }
            other => panic!("expected PreviewInstrument, got {other:?}"),
        }
    }
}
