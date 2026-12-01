//! Node parameter translation, terminal sink creation, modulation wiring, and audio summing.

mod param_translation;

pub use param_translation::{
    append_runtime_companion_updates, default_spawned_node_param_si,
    poly_synth_patch_default_cutoff_hz, scale_ladder_filter_drive, scale_polysynth_drive_to_timbre,
    scale_scalar_engine_parameter, scale_waveguide_decay_to_feedback, translate_node_parameters,
};

use super::{
    CompiledGraph, ENV_MOD_SCALING, HashMap, LfoShape, MODE_OVERDRIVE, MODULE_LFO,
    MODULE_MASTER_BUS, MODULE_MIXER, MODULE_OSCILLATOR, MODULE_POLY_SYNTH, MODULE_REVERB,
    MODULE_SYNTH, NODE_MASTER, NodeId, PARAM_BRIGHTNESS, PARAM_CUT, PARAM_CUTOFF, PARAM_DAMP,
    PARAM_DAMPING, PARAM_DECAY, PARAM_ENV_MOD, PARAM_FREQ, PARAM_FREQUENCY, PARAM_GAIN, PARAM_MODE,
    PARAM_OSC, PARAM_OSC1, PARAM_OSC1_WAVEFORM, PARAM_OSC2, PARAM_OSC2_WAVEFORM, PARAM_OSC3,
    PARAM_OSC3_WAVEFORM, PARAM_PITCH, PARAM_RES, PARAM_RESONANCE, PARAM_ROOM, PARAM_SHAPE,
    PARAM_TONE, PARAM_TYPE, PARAM_VOL, PARAM_VOLUME, PARAM_WAVE, PARAM_WAVEFORM, PORT_INPUT,
    PORT_OUT, PolySynthPatch, SerializedNode, SerializedWire, String, ToString, Vec,
    create_summing_submixer, generate_node_id,
    modulation_mapping::{insert_delta_mod_map, insert_mod_map, plan_mod_map, plan_multi_mod_map},
    module_registry, resolve_source_port, resolve_target_port,
};

/// Phase 2: Ensure terminal sink nodes exist if any connection targets "out" or "master".
pub fn create_terminal_sinks(
    compiled: &CompiledGraph,
    nodes: &mut HashMap<NodeId, SerializedNode>,
    name_to_node_id: &mut HashMap<String, NodeId>,
    name_to_canonical_module: &mut HashMap<String, String>,
) {
    let canonical_terminal = NODE_MASTER.to_string();
    for conn in &compiled.connections {
        if crate::types::constants::is_terminal_node(&conn.target_id)
            && !name_to_node_id.contains_key(&canonical_terminal)
        {
            let mut existing_aliases: alloc::vec::Vec<(&String, &NodeId)> = name_to_node_id
                .iter()
                .filter(|(name, _)| crate::types::constants::is_terminal_node(name))
                .collect();
            existing_aliases.sort_by_key(|(a, _)| *a);

            let existing_terminal_id =
                existing_aliases.first().map(|&(_, &nid)| nid).or_else(|| {
                    let mut master_bus_ids = name_to_canonical_module
                        .iter()
                        .filter(|(_, m)| m.as_str() == MODULE_MASTER_BUS)
                        .filter_map(|(name, _)| name_to_node_id.get(name).copied());
                    let first = master_bus_ids.next()?;
                    if master_bus_ids.next().is_none() {
                        Some(first)
                    } else {
                        None
                    }
                });

            let term_id = if let Some(existing_id) = existing_terminal_id {
                existing_id
            } else {
                let new_id = generate_node_id();
                nodes.insert(
                    new_id,
                    SerializedNode {
                        module_type: MODULE_MASTER_BUS.to_string(),
                        parameters: HashMap::new(),
                    },
                );
                new_id
            };
            name_to_node_id.insert(canonical_terminal.clone(), term_id);
            name_to_canonical_module
                .insert(canonical_terminal.clone(), MODULE_MASTER_BUS.to_string());
            break;
        }
    }
    if let Some(&term_node_id) = name_to_node_id.get(&canonical_terminal) {
        if !name_to_node_id.contains_key("master") {
            name_to_node_id.insert("master".to_string(), term_node_id);
            name_to_canonical_module.insert("master".to_string(), MODULE_MASTER_BUS.to_string());
        }
        for conn in &compiled.connections {
            if crate::types::constants::is_terminal_node(&conn.target_id)
                && !name_to_node_id.contains_key(&conn.target_id)
            {
                name_to_node_id.insert(conn.target_id.clone(), term_node_id);
                name_to_canonical_module
                    .insert(conn.target_id.clone(), MODULE_MASTER_BUS.to_string());
            }
        }
    }

    for (name, canon_mod) in name_to_canonical_module.iter_mut() {
        if canon_mod == audio_engine::modules::names::MODULE_TRACK_BUS
            || (canon_mod == MODULE_MASTER_BUS && !super::is_known_audio_module(MODULE_MASTER_BUS))
        {
            *canon_mod = super::MODULE_AMPLIFIER.to_string();
            if let Some(&nid) = name_to_node_id.get(name)
                && let Some(snode) = nodes.get_mut(&nid)
            {
                snode.module_type = super::MODULE_AMPLIFIER.to_string();
            }
        }
    }
}

const DEFAULT_MOD_AMOUNT: f32 = 1.0;
const UNITY_MIX_GAIN: f32 = 1.0;
const MAX_MIXER_SUM_INPUTS: usize = 16;

struct ResolvedModCable<'a> {
    src_id: NodeId,
    source_port: String,
    target_param: &'a str,
    amount: f32,
    offset: Option<f32>,
}

struct ModPortGroup<'a> {
    tgt_id: NodeId,
    tgt_module: &'a str,
    target_port: String,
    cables: Vec<ResolvedModCable<'a>>,
}

fn sum_serialized_sources(
    sources: &[(NodeId, String)],
    nodes: &mut HashMap<NodeId, SerializedNode>,
    wires: &mut Vec<SerializedWire>,
) -> (NodeId, String) {
    if sources.len() == 1 {
        return sources[0].clone();
    }
    if sources.len() <= MAX_MIXER_SUM_INPUTS {
        let mixer_id = generate_node_id();
        let mut params = HashMap::new();
        params.insert(PARAM_GAIN.to_string(), UNITY_MIX_GAIN);
        for (idx, (src_node, src_port)) in sources.iter().enumerate() {
            params.insert(alloc::format!("gain{idx}"), UNITY_MIX_GAIN);
            wires.push(SerializedWire {
                source_node: *src_node,
                source_port: src_port.clone(),
                target_node: mixer_id,
                target_port: alloc::format!("in{idx}"),
            });
        }
        nodes.insert(
            mixer_id,
            SerializedNode {
                module_type: MODULE_MIXER.to_string(),
                parameters: params,
            },
        );
        return (mixer_id, PORT_OUT.to_string());
    }
    let chunk_sources: Vec<(NodeId, String)> = sources
        .chunks(MAX_MIXER_SUM_INPUTS)
        .map(|chunk| sum_serialized_sources(chunk, nodes, wires))
        .collect();
    sum_serialized_sources(&chunk_sources, nodes, wires)
}

fn apply_plugin_param_mod_id(
    tgt_id: NodeId,
    tgt_module: &str,
    target_param: &str,
    nodes: &mut HashMap<NodeId, SerializedNode>,
) {
    let is_plugin_target = tgt_module == crate::types::constants::MODULE_VST3
        || tgt_module == crate::types::constants::MODULE_CLAP;
    let plugin_param_id = super::parse_plugin_param_id(target_param).or_else(|| {
        if is_plugin_target {
            audio_engine::modules::plugin_host_common::resolve_default_plugin_param_name(
                target_param,
            )
        } else {
            None
        }
    });
    if let Some(id_num) = plugin_param_id
        && let Some(target_node) = nodes.get_mut(&tgt_id)
    {
        target_node
            .parameters
            .insert("param_mod_id".to_string(), id_num as f32);
    }
}

#[must_use]
fn map_companion_filter_mod_param(target_param: &str) -> Option<&'static str> {
    match target_param.trim().to_ascii_lowercase().as_str() {
        "cutoff" | "cut" | "lpf" => Some(PARAM_CUTOFF),
        "res" | "resonance" => Some(PARAM_RES),
        "drive" | "drv" => Some(crate::evaluator::constants::PARAM_DRIVE),
        _ => None,
    }
}

#[must_use]
fn is_companion_mod_cable_already_present(
    compiled: &CompiledGraph,
    conn: &crate::types::AudioConnection,
    af_name: &str,
    af_module: &str,
    af_port: &str,
) -> bool {
    compiled.connections.iter().any(|c| {
        c.is_modulation
            && c.source_id == conn.source_id
            && c.source_port == conn.source_port
            && c.target_id == af_name
            && c.mod_amount == conn.mod_amount
            && c.mod_offset == conn.mod_offset
            && super::resolve_modulation_target_port(
                af_module,
                c.target_param.as_deref().unwrap_or(PARAM_CUTOFF),
            )
            .as_deref()
                == Some(af_port)
    })
}

fn push_mod_cable_to_group<'a>(
    group_indices: &mut HashMap<(NodeId, String), usize>,
    groups: &mut Vec<ModPortGroup<'a>>,
    tgt_id: NodeId,
    tgt_module: &'a str,
    target_port: String,
    cable: ResolvedModCable<'a>,
) {
    let key = (tgt_id, target_port.clone());
    if let Some(&idx) = group_indices.get(&key) {
        groups[idx].cables.push(cable);
    } else {
        let idx = groups.len();
        group_indices.insert(key, idx);
        groups.push(ModPortGroup {
            tgt_id,
            tgt_module,
            target_port,
            cables: alloc::vec![cable],
        });
    }
}

/// Phase 3: Process all modulation connections into `SerializedWire` entries.
#[must_use]
pub fn wire_modulation(
    compiled: &CompiledGraph,
    nodes: &mut HashMap<NodeId, SerializedNode>,
    name_to_node_id: &HashMap<String, NodeId>,
    name_to_canonical_module: &HashMap<String, String>,
) -> Vec<SerializedWire> {
    let mut group_indices: HashMap<(NodeId, String), usize> = HashMap::new();
    let mut groups: Vec<ModPortGroup<'_>> = Vec::new();
    for conn in &compiled.connections {
        if !conn.is_modulation {
            continue;
        }
        let (Some(&src_id), Some(&tgt_id)) = (
            name_to_node_id.get(&conn.source_id),
            name_to_node_id.get(&conn.target_id),
        ) else {
            continue;
        };
        let target_param = conn.target_param.as_deref().unwrap_or(PARAM_CUTOFF);
        let src_module = name_to_canonical_module
            .get(&conn.source_id)
            .map_or("", String::as_str);
        let tgt_module = name_to_canonical_module
            .get(&conn.target_id)
            .map_or("", String::as_str);
        let source_port = resolve_source_port(src_module, conn.source_port.as_deref());
        let amount = conn.mod_amount.map_or(DEFAULT_MOD_AMOUNT, |s| s as f32);
        let offset = conn.mod_offset.map(|o| o as f32);

        let mut routed_to_companion_filter = false;
        if let Some(mapped_filter_param) = map_companion_filter_mod_param(target_param) {
            let af_name =
                alloc::format!("{}{}", conn.target_id, crate::evaluator::AUTO_FILTER_SUFFIX);
            if let Some(&af_id) = name_to_node_id.get(&af_name)
                && let Some(af_port) = super::resolve_modulation_target_port(
                    crate::types::constants::MODULE_LADDER_FILTER,
                    mapped_filter_param,
                )
            {
                let af_module = name_to_canonical_module.get(&af_name).map_or(
                    crate::types::constants::MODULE_LADDER_FILTER,
                    String::as_str,
                );
                if !is_companion_mod_cable_already_present(
                    compiled, conn, &af_name, af_module, &af_port,
                ) {
                    push_mod_cable_to_group(
                        &mut group_indices,
                        &mut groups,
                        af_id,
                        af_module,
                        af_port,
                        ResolvedModCable {
                            src_id,
                            source_port: source_port.clone(),
                            target_param: mapped_filter_param,
                            amount,
                            offset,
                        },
                    );
                }
                routed_to_companion_filter = true;
            }
        }

        if routed_to_companion_filter && tgt_module == crate::types::constants::MODULE_SAMPLER {
            continue;
        }
        let primary_param = match target_param.trim().to_ascii_lowercase().as_str() {
            "lpf" => PARAM_CUTOFF,
            "drv" => crate::evaluator::constants::PARAM_DRIVE,
            _ => target_param,
        };
        let Some(target_port) = super::resolve_modulation_target_port(tgt_module, primary_param)
        else {
            if !routed_to_companion_filter {
                audio_engine::logging::warn!(
                    "wire_modulation: skipping unmodulatable target port '{target_param}' on module '{tgt_module}'"
                );
            }
            continue;
        };
        push_mod_cable_to_group(
            &mut group_indices,
            &mut groups,
            tgt_id,
            tgt_module,
            target_port,
            ResolvedModCable {
                src_id,
                source_port,
                target_param: primary_param,
                amount,
                offset,
            },
        );
    }

    let mut modulation_wires = Vec::new();
    for group in groups {
        wire_modulation_port_group(group, nodes, &mut modulation_wires);
    }
    modulation_wires
}

fn wire_modulation_port_group(
    mut group: ModPortGroup<'_>,
    nodes: &mut HashMap<NodeId, SerializedNode>,
    modulation_wires: &mut Vec<SerializedWire>,
) {
    if group.cables.len() == 1 {
        let cable = group.cables.remove(0);
        wire_single_modulation_cable(
            group.tgt_id,
            group.tgt_module,
            group.target_port,
            cable,
            nodes,
            modulation_wires,
        );
    } else {
        wire_multi_modulation_port_group(group, nodes, modulation_wires);
    }
}

fn wire_single_modulation_cable(
    tgt_id: NodeId,
    tgt_module: &str,
    target_port: String,
    cable: ResolvedModCable<'_>,
    nodes: &mut HashMap<NodeId, SerializedNode>,
    modulation_wires: &mut Vec<SerializedWire>,
) {
    let mod_map = nodes.get(&tgt_id).and_then(|target| {
        plan_mod_map(
            tgt_module,
            &target_port,
            &target.parameters,
            cable.amount,
            cable.offset,
        )
    });
    if let Some(config) = mod_map {
        let map_id = insert_mod_map(nodes, config);
        modulation_wires.push(SerializedWire {
            source_node: cable.src_id,
            source_port: cable.source_port,
            target_node: map_id,
            target_port: PORT_INPUT.to_string(),
        });
        modulation_wires.push(SerializedWire {
            source_node: map_id,
            source_port: PORT_OUT.to_string(),
            target_node: tgt_id,
            target_port,
        });
        return;
    }
    apply_plugin_param_mod_id(tgt_id, tgt_module, cable.target_param, nodes);
    modulation_wires.push(SerializedWire {
        source_node: cable.src_id,
        source_port: cable.source_port,
        target_node: tgt_id,
        target_port,
    });
}

fn wire_multi_modulation_port_group(
    group: ModPortGroup<'_>,
    nodes: &mut HashMap<NodeId, SerializedNode>,
    modulation_wires: &mut Vec<SerializedWire>,
) {
    let ModPortGroup {
        tgt_id,
        tgt_module,
        target_port,
        cables,
    } = group;

    let specs: Vec<(f32, Option<f32>)> = cables.iter().map(|c| (c.amount, c.offset)).collect();
    let multi_plan = nodes.get(&tgt_id).and_then(|target| {
        plan_multi_mod_map(tgt_module, &target_port, &target.parameters, &specs)
    });
    if let Some((delta_configs, outer_config)) = multi_plan {
        let mut delta_streams = Vec::with_capacity(cables.len());
        for (cable, delta_cfg) in cables.into_iter().zip(delta_configs) {
            let delta_id = insert_delta_mod_map(nodes, delta_cfg);
            modulation_wires.push(SerializedWire {
                source_node: cable.src_id,
                source_port: cable.source_port,
                target_node: delta_id,
                target_port: PORT_INPUT.to_string(),
            });
            delta_streams.push((delta_id, PORT_OUT.to_string()));
        }
        let (sum_id, sum_port) = sum_serialized_sources(&delta_streams, nodes, modulation_wires);
        let outer_id = insert_mod_map(nodes, outer_config);
        modulation_wires.push(SerializedWire {
            source_node: sum_id,
            source_port: sum_port,
            target_node: outer_id,
            target_port: PORT_INPUT.to_string(),
        });
        modulation_wires.push(SerializedWire {
            source_node: outer_id,
            source_port: PORT_OUT.to_string(),
            target_node: tgt_id,
            target_port,
        });
        return;
    }

    let mut rel_streams = Vec::with_capacity(cables.len());
    for cable in cables {
        apply_plugin_param_mod_id(tgt_id, tgt_module, cable.target_param, nodes);
        let att_cfg = nodes.get(&tgt_id).and_then(|target| {
            plan_mod_map(
                tgt_module,
                &target_port,
                &target.parameters,
                cable.amount,
                cable.offset,
            )
        });
        if let Some(cfg) = att_cfg {
            let att_id = insert_delta_mod_map(nodes, cfg);
            modulation_wires.push(SerializedWire {
                source_node: cable.src_id,
                source_port: cable.source_port,
                target_node: att_id,
                target_port: PORT_INPUT.to_string(),
            });
            rel_streams.push((att_id, PORT_OUT.to_string()));
        } else {
            rel_streams.push((cable.src_id, cable.source_port));
        }
    }
    let (sum_id, sum_port) = sum_serialized_sources(&rel_streams, nodes, modulation_wires);
    modulation_wires.push(SerializedWire {
        source_node: sum_id,
        source_port: sum_port,
        target_node: tgt_id,
        target_port,
    });
}

/// Grouping of incoming audio connections keyed by (target node name, optional target port),
/// used to deterministically order summing-mixer wiring.
pub type GroupedAudioTargets<'a> = Vec<(
    (String, Option<String>),
    Vec<&'a crate::types::AudioConnection>,
)>;

/// Phase 4: Deduplicate audio connections and insert summing mixers where multiple
/// sources target the same node.
#[must_use]
pub fn deduplicate_and_wire_audio(
    compiled: &CompiledGraph,
    nodes: &mut HashMap<NodeId, SerializedNode>,
    name_to_node_id: &HashMap<String, NodeId>,
    name_to_canonical_module: &HashMap<String, String>,
) -> Vec<SerializedWire> {
    let mut unique_connections = Vec::new();
    let mut seen_conn = hashbrown::HashSet::new();
    for conn in &compiled.connections {
        if conn.is_modulation {
            continue;
        }
        let key = (
            conn.source_id.clone(),
            conn.source_port.clone(),
            conn.target_id.clone(),
            conn.target_param.clone(),
        );
        if seen_conn.insert(key) {
            unique_connections.push(conn);
        }
    }

    let mut incoming_by_target: HashMap<
        (String, Option<String>),
        Vec<&crate::types::AudioConnection>,
    > = HashMap::new();
    for conn in &unique_connections {
        incoming_by_target
            .entry((conn.target_id.clone(), conn.target_param.clone()))
            .or_default()
            .push(conn);
    }

    let mut wires = Vec::new();
    let mut grouped_targets: GroupedAudioTargets<'_> = incoming_by_target.into_iter().collect();
    grouped_targets.sort_by(|a, b| a.0.cmp(&b.0));
    for ((tgt_name, tgt_param), in_conns) in grouped_targets {
        let Some(&tgt_id) = name_to_node_id.get(&tgt_name) else {
            continue;
        };
        let tgt_module = name_to_canonical_module
            .get(&tgt_name)
            .map_or("", String::as_str);
        let target_port = resolve_target_port(tgt_module, tgt_param.as_deref());

        if tgt_param.is_none() && tgt_module == MODULE_MIXER {
            wire_mixer_inputs(
                &in_conns,
                tgt_id,
                nodes,
                &mut wires,
                name_to_node_id,
                name_to_canonical_module,
            );
        } else if in_conns.len() == 1 {
            let conn = in_conns[0];
            if let Some(&src_id) = name_to_node_id.get(&conn.source_id) {
                let src_module = name_to_canonical_module
                    .get(&conn.source_id)
                    .map_or("", String::as_str);
                let source_port = resolve_source_port(src_module, conn.source_port.as_deref());
                wires.push(SerializedWire {
                    source_node: src_id,
                    source_port,
                    target_node: tgt_id,
                    target_port,
                });
            }
        } else if in_conns.len() <= 16 {
            let mixer_node_id = create_summing_submixer(
                &in_conns,
                nodes,
                &mut wires,
                name_to_node_id,
                name_to_canonical_module,
            );
            wires.push(SerializedWire {
                source_node: mixer_node_id,
                source_port: PORT_OUT.to_string(),
                target_node: tgt_id,
                target_port,
            });
        } else {
            wire_tree_summing_submixers(
                &in_conns,
                tgt_id,
                target_port,
                nodes,
                &mut wires,
                name_to_node_id,
                name_to_canonical_module,
            );
        }
    }

    add_aux_send_wires(
        &unique_connections,
        name_to_node_id,
        name_to_canonical_module,
        &mut wires,
    );
    auto_tap_master_into_video_out(name_to_node_id, name_to_canonical_module, &mut wires);
    wires
}

fn wire_tree_summing_submixers(
    in_conns: &[&crate::types::AudioConnection],
    tgt_id: NodeId,
    target_port: String,
    nodes: &mut HashMap<NodeId, SerializedNode>,
    wires: &mut Vec<SerializedWire>,
    name_to_node_id: &HashMap<String, NodeId>,
    name_to_canonical_module: &HashMap<String, String>,
) {
    let final_mixer_id = generate_node_id();
    let mut final_params = HashMap::new();
    final_params.insert(PARAM_GAIN.to_string(), 1.0_f32);
    for sub_idx in 0..in_conns.chunks(16).len() {
        final_params.insert(alloc::format!("gain{sub_idx}"), 1.0_f32);
    }
    nodes.insert(
        final_mixer_id,
        SerializedNode {
            module_type: MODULE_MIXER.to_string(),
            parameters: final_params,
        },
    );
    for (sub_idx, chunk) in in_conns.chunks(16).enumerate() {
        let sub_mixer_id = create_summing_submixer(
            chunk,
            nodes,
            wires,
            name_to_node_id,
            name_to_canonical_module,
        );
        wires.push(SerializedWire {
            source_node: sub_mixer_id,
            source_port: PORT_OUT.to_string(),
            target_node: final_mixer_id,
            target_port: alloc::format!("in{sub_idx}"),
        });
    }
    wires.push(SerializedWire {
        source_node: final_mixer_id,
        source_port: PORT_OUT.to_string(),
        target_node: tgt_id,
        target_port,
    });
}

fn auto_tap_master_into_video_out(
    name_to_node_id: &HashMap<String, NodeId>,
    name_to_canonical_module: &HashMap<String, String>,
    wires: &mut Vec<SerializedWire>,
) {
    let Some(&master_id) = name_to_node_id.get(NODE_MASTER) else {
        return;
    };
    let mut video_nodes: Vec<(&String, &NodeId)> = name_to_node_id
        .iter()
        .filter(|(name, _)| {
            name_to_canonical_module
                .get(*name)
                .is_some_and(|m| m == audio_engine::modules::names::MODULE_VIDEO_OUT)
        })
        .collect();
    video_nodes.sort_by(|a, b| a.0.cmp(b.0));
    for (_, &video_id) in video_nodes {
        let has_in_wire = wires
            .iter()
            .any(|w| w.target_node == video_id && w.target_port == "in");
        if !has_in_wire {
            wires.push(SerializedWire {
                source_node: master_id,
                source_port: PORT_OUT.to_string(),
                target_node: video_id,
                target_port: "in".to_string(),
            });
        }
    }
}

/// Derive the aux *send* wires (`mixer.auxN_out -> fx.in`) that pair with each aux
/// *return* connection (`fx.out -> mixer.auxN_in`).
pub fn add_aux_send_wires(
    unique_connections: &[&crate::types::AudioConnection],
    name_to_node_id: &HashMap<String, NodeId>,
    name_to_canonical_module: &HashMap<String, String>,
    wires: &mut Vec<SerializedWire>,
) {
    for conn in unique_connections {
        if conn.is_modulation {
            continue;
        }
        let Some(param) = conn.target_param.as_deref() else {
            continue;
        };
        let tgt_module = name_to_canonical_module
            .get(&conn.target_id)
            .map_or("", String::as_str);
        if tgt_module != MODULE_MIXER {
            continue;
        }
        let aux_out_port = match param {
            "aux1_in" => "aux1_out",
            "aux2_in" => "aux2_out",
            _ => continue,
        };
        let (Some(&mixer_id), Some(&fx_id)) = (
            name_to_node_id.get(&conn.target_id),
            name_to_node_id.get(&conn.source_id),
        ) else {
            continue;
        };
        let fx_module = name_to_canonical_module
            .get(&conn.source_id)
            .map_or("", String::as_str);
        let fx_in_port = resolve_target_port(fx_module, None);
        wires.push(SerializedWire {
            source_node: mixer_id,
            source_port: aux_out_port.to_string(),
            target_node: fx_id,
            target_port: fx_in_port,
        });
    }
}

/// Wires sources into a `MixerNode` target, handling channel assignment and sub-mixer creation
/// when more than 16 sources are present.
pub fn wire_mixer_inputs(
    in_conns: &[&crate::types::AudioConnection],
    tgt_id: NodeId,
    nodes: &mut HashMap<NodeId, SerializedNode>,
    wires: &mut Vec<SerializedWire>,
    name_to_node_id: &HashMap<String, NodeId>,
    name_to_canonical_module: &HashMap<String, String>,
) {
    if in_conns.len() <= 16 {
        for (ch_idx, conn) in in_conns.iter().enumerate() {
            if let Some(&src_id) = name_to_node_id.get(&conn.source_id) {
                let src_module = name_to_canonical_module
                    .get(&conn.source_id)
                    .map_or("", String::as_str);
                let source_port = resolve_source_port(src_module, conn.source_port.as_deref());
                wires.push(SerializedWire {
                    source_node: src_id,
                    source_port,
                    target_node: tgt_id,
                    target_port: alloc::format!("in{ch_idx}"),
                });
            }
        }
    } else {
        for (sub_idx, chunk) in in_conns.chunks(16).enumerate() {
            let sub_mixer_id = create_summing_submixer(
                chunk,
                nodes,
                wires,
                name_to_node_id,
                name_to_canonical_module,
            );
            wires.push(SerializedWire {
                source_node: sub_mixer_id,
                source_port: PORT_OUT.to_string(),
                target_node: tgt_id,
                target_port: alloc::format!("in{sub_idx}"),
            });
        }
    }
}

#[must_use]
pub fn resolve_video_scene_tag_id(lower: &str) -> Option<f32> {
    if !lower.is_empty() && lower.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match lower {
        "cyberpunk_spectrum" | "cyberpunk" | "outrun" | "default" => Some(0.0_f32),
        "studio_meters" | "studio" | "meters" | "waterfall" | "spectrogram" | "analyzer" => {
            Some(1.0_f32)
        }
        "lissajous_oscilloscope" | "lissajous" | "oscilloscope" | "vector" | "xy" | "crt" => {
            Some(2.0_f32)
        }
        "neon_tunnel" | "tunnel" | "warp_tunnel" | "hyper_tunnel" | "cyber_tunnel" | "warp" => {
            Some(3.0_f32)
        }
        "fractal_mandala" | "mandala" | "fractal" | "kaleidoscope" | "kleinian" | "mandelbulb"
        | "crystal" => Some(4.0_f32),
        "plasma_aurora" | "aurora" | "plasma" | "nebula" | "ferrofluid" | "metaballs" => {
            Some(5.0_f32)
        }
        "radial_harmonics" | "radial" | "polar_harmonics" | "circular" | "rings"
        | "harmonic_ring" => Some(6.0_f32),
        "chladni_cymatics" | "cymatics" | "chladni" | "nodal" | "standing_wave" | "resonator" => {
            Some(7.0_f32)
        }
        "synthwave_canyon" | "canyon" | "synthwave" | "wireframe_canyon" | "mountains"
        | "valley" => Some(8.0_f32),
        "voronoi_caustics" | "voronoi" | "caustics" | "cells" | "bioluminescent" | "cellular"
        | "reef" => Some(9.0_f32),
        "quantum_attractor" | "quantum" | "attractor" | "lorenz" | "orbitals"
        | "strange_attractor" => Some(10.0_f32),
        "blackhole_gravitational"
        | "blackhole"
        | "black_hole"
        | "gravitational"
        | "singularity"
        | "gargantua"
        | "event_horizon"
        | "accretion" => Some(11.0_f32),
        "cyber_city_rain" | "cyber_city" | "city_rain" | "neon_city" | "tokyo_rain" | "skyline"
        | "metropolis" => Some(12.0_f32),
        "crystal_cavern" | "cavern" | "amethyst" | "crystal_cave" | "geode" | "crystals" => {
            Some(13.0_f32)
        }
        "solar_eclipse" | "eclipse" | "corona" | "solar_corona" | "diamond_ring" | "totality" => {
            Some(14.0_f32)
        }
        "lotus_zen_garden" | "lotus" | "zen_garden" | "zen" | "sacred_lotus" | "water_lily"
        | "pond" => Some(15.0_f32),
        "celestial_magnetosphere"
        | "itunes_magnetosphere"
        | "magnetosphere"
        | "itunes"
        | "itunes_cosmos"
        | "apple_cosmos"
        | "apple"
        | "cosmos"
        | "space_ribbon"
        | "celestial" => Some(16.0_f32),
        "minimal_spline" | "minimal_curve" | "minimal" | "spline" | "black_curve" | "curve"
        | "op1" | "braun" | "monochrome_curve" | "clean_curve" => Some(17.0_f32),
        "custom" | "custom_shader" | "user" | "user_shader" | "shader" | "script" | "tona" => {
            Some(18.0_f32)
        }
        _ => None,
    }
}

/// Resolves a symbolic tag or string value for a `VideoOut` parameter to its canonical numeric ID.
#[must_use]
pub fn resolve_video_out_tag_value(p_key: &str, raw_tag: &str) -> Option<(&'static str, f32)> {
    let lower = raw_tag.trim().trim_start_matches('#').to_ascii_lowercase();
    if !lower.is_empty() && lower.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match p_key {
        "palette" | "preset" | "style" | "preset_id" | "scene" => {
            Some(("palette", resolve_video_scene_tag_id(&lower)?))
        }
        "target_scene" | "scene_b" | "morph_target" | "next_scene" | "blend_scene" => {
            Some(("target_scene", resolve_video_scene_tag_id(&lower)?))
        }
        "transition_mode" | "transition" | "morph_style" | "blend_mode" => {
            let val = match lower.as_str() {
                "auto" | "default" => 0.0_f32,
                "portal" | "iris" | "singularity" | "wormhole" => 1.0_f32,
                "crossfade" | "dissolve" | "blend" | "smooth" => 2.0_f32,
                "vortex" | "spiral" | "twist" | "swirl" => 3.0_f32,
                "shockwave" | "wave" | "ripple" | "ring" => 4.0_f32,
                "luma_burn" | "luma" | "burn" | "plasma_melt" | "melt" => 5.0_f32,
                _ => return None,
            };
            Some(("transition_mode", val))
        }
        "spectrum_mode" | "spectrum" => {
            let val = match lower.as_str() {
                "auto" | "default" => 0.0_f32,
                "off" | "none" | "hidden" => 1.0_f32,
                "horizon_bars" | "horizon" | "outrun_bars" => 2.0_f32,
                "studio_analyzer" | "studio" | "analyzer" | "waterfall" => 3.0_f32,
                "top_hud" | "hud" | "top_strip" | "telemetry" => 4.0_f32,
                "mirror_eq" | "mirror" | "symmetric_eq" | "center_eq" => 5.0_f32,
                "bottom_flame" | "flame" | "fire_eq" | "aurora_bars" => 6.0_f32,
                _ => return None,
            };
            Some(("spectrum_mode", val))
        }
        "scope_mode" | "scope" => {
            let val = match lower.as_str() {
                "auto" | "default" => 0.0_f32,
                "off" | "none" | "hidden" => 1.0_f32,
                "split_hud" | "split" | "hud" | "corner_hud" => 2.0_f32,
                "full_lissajous" | "lissajous" | "xy" | "vector_crt" => 3.0_f32,
                "portal_octagon" | "octagon" | "portal" | "tunnel_scope" => 4.0_f32,
                "circular_halo" | "halo" | "ring" | "orbital_ring" => 5.0_f32,
                "ribbon_3d" | "ribbon" | "horizon_wave" | "laser_wave" => 6.0_f32,
                _ => return None,
            };
            Some(("scope_mode", val))
        }
        "color_theme" | "theme" => {
            let theme = crate::visual_vocabulary::VisualTheme::from_tag(&lower)?;
            Some(("color_theme", theme.id() as f32))
        }
        "mirror_mode" | "mirror" => {
            let val = match lower.as_str() {
                "off" | "none" | "default" => 0.0_f32,
                "horizontal" | "horiz" | "x" | "bilateral" => 1.0_f32,
                "vertical" | "vert" | "y" | "horizon_reflect" => 2.0_f32,
                "quad" | "four_way" | "xy" => 3.0_f32,
                "polar" | "octagonal" | "radial" => 4.0_f32,
                _ => return None,
            };
            Some(("mirror_mode", val))
        }
        _ => None,
    }
}

#[cfg(test)]
mod wiring_unit_tests {
    use super::*;
    use crate::types::{
        AudioNodeConfig,
        constants::{MODULE_COMPRESSOR, PARAM_ATTACK, PARAM_RELEASE},
    };

    #[test]
    fn test_canonical_parameter_takes_precedence_over_alias() {
        let mut params = HashMap::new();
        params.insert("gain".to_string(), serde_json::json!(0.85));
        params.insert("vol".to_string(), serde_json::json!(0.25));
        let cfg = AudioNodeConfig {
            id: "lead".to_string(),
            module_type: MODULE_POLY_SYNTH.to_string(),
            params,
        };
        let translated = translate_node_parameters(&cfg, MODULE_POLY_SYNTH);
        assert_eq!(translated.get(PARAM_GAIN).copied(), Some(0.85_f32));
    }

    #[test]
    fn test_dynamics_ms_scaling_converts_seconds_to_ms() {
        let mut params = HashMap::new();
        params.insert("attack".to_string(), serde_json::json!(0.015));
        params.insert("release".to_string(), serde_json::json!(0.120));
        let cfg = AudioNodeConfig {
            id: "comp".to_string(),
            module_type: MODULE_COMPRESSOR.to_string(),
            params,
        };
        let translated = translate_node_parameters(&cfg, MODULE_COMPRESSOR);
        assert!((translated[PARAM_ATTACK] - 15.0).abs() < 1e-3);
        assert!((translated[PARAM_RELEASE] - 120.0).abs() < 1e-3);
    }

    #[test]
    fn test_transient_shaper_db_amounts_are_not_ms_scaled() {
        const ATTACK_DB: f32 = -4.0;
        const SUSTAIN_DB: f32 = 2.5;
        const SUSTAIN_PARAM: &str = "sustain";
        let mut params = HashMap::new();
        params.insert(PARAM_ATTACK.to_string(), serde_json::json!(ATTACK_DB));
        params.insert(SUSTAIN_PARAM.to_string(), serde_json::json!(SUSTAIN_DB));
        let cfg = AudioNodeConfig {
            id: "shaper".to_string(),
            module_type: crate::types::constants::MODULE_TRANSIENT_SHAPER.to_string(),
            params,
        };
        let translated =
            translate_node_parameters(&cfg, crate::types::constants::MODULE_TRANSIENT_SHAPER);
        assert_eq!(translated.get(PARAM_ATTACK).copied(), Some(ATTACK_DB));
        assert_eq!(translated.get(SUSTAIN_PARAM).copied(), Some(SUSTAIN_DB));
    }

    #[test]
    fn test_poly_synth_drive_maps_to_timbre_without_auto_filter() {
        assert!(
            !crate::evaluator::routing_graph::arg_requests_auto_filter(MODULE_POLY_SYNTH, "drive"),
            "PolySynth exposes timbre natively for drive; must not auto-insert a static LadderFilter"
        );
        let mut params = HashMap::new();
        params.insert("drive".to_string(), serde_json::json!(0.14));
        let cfg = AudioNodeConfig {
            id: "lead".to_string(),
            module_type: MODULE_POLY_SYNTH.to_string(),
            params,
        };
        let translated = translate_node_parameters(&cfg, MODULE_POLY_SYNTH);
        assert!((translated["timbre"] - 0.14).abs() < 1e-4);
    }
}
