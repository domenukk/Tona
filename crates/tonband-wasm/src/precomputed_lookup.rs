//! Precomputed zero-allocation runtime lookup tables (`PrecomputedRuntimeLookup`)
//! for [`crate::WasmAudioRuntime`] (`ML.79`).

use audio_engine::graph::{NodeId, ParamUnit};
use tonalang::{
    audio_engine_bridge::resolve_canonical_module,
    evaluator::routing_graph::{find_root_generator_ref, is_generator_module},
    types::{
        AudioNodeConfig, CompiledGraph, MacroScalingKind, MacroTargetBinding,
        constants::{MODULE_DRUM_MACHINE, MODULE_SAMPLER, NODE_MASTER},
    },
};

use crate::{
    WasmAudioRuntime,
    constants::{
        BUS_MEMBERS_PARAM, DEFAULT_MACRO_VALUE, DRUM_TARGET_GM_NOTES, FADER_SUFFIX, FILTER_SUFFIX,
        FX_INFIX, GM_NOTE_CLAP, GM_NOTE_CLOSED_HAT, GM_NOTE_KICK, GM_NOTE_LOW_TOM,
        GM_NOTE_OPEN_HAT, GM_NOTE_RIDE, GM_NOTE_SNARE, MIDI_SCRATCH_EVENTS_PER_NODE,
        MIN_POOL_WARM_BUFFERS, MIN_SINGLE_MIDI_SCRATCH_CAP, MOD_PREFIX, MODULE_DRUM_SYNTH_NAME,
        MODULE_REVERB_NAME, PARAM_CUTOFF, PARAM_DRIVE, PARAM_FEEDBACK, PARAM_FREEZE, PARAM_GAIN,
        PARAM_HPF_CUTOFF, PARAM_MIX, PARAM_MUTED, PARAM_RELEASE, PARAM_RESONANCE, PARAM_TIME,
        PHASE_SUFFIX, PREFADER_SEND_INFIX, PUNCH_DEFAULT_CUTOFF_HZ, PUNCH_DEFAULT_DRIVE,
        PUNCH_DEFAULT_FEEDBACK, PUNCH_DEFAULT_FREEZE, PUNCH_DEFAULT_HPF_HZ, PUNCH_DEFAULT_MIX,
        PUNCH_DEFAULT_RELEASE_SECS, PUNCH_DEFAULT_RESONANCE, PUNCH_DEFAULT_TIME_SECS,
        SAMPLE_PARAM_KEYS, SEND_INFIX, SRC_SUFFIX, STRIP_SUFFIX,
    },
    param_intern::{contains_ascii_case_insensitive, static_param_cow},
    telemetry_ext::{is_return_bus_name, send_bus_name_to_bit},
};

fn collect_bfs_indices(start_idx: usize, adj: &[Vec<usize>]) -> Vec<usize> {
    let count = adj.len();
    let mut visited = vec![false; count];
    let mut stack = Vec::with_capacity(count);
    let mut reachable = Vec::new();
    visited[start_idx] = true;
    stack.push(start_idx);
    while let Some(cur) = stack.pop() {
        for &next in &adj[cur] {
            if !visited[next] {
                visited[next] = true;
                reachable.push(next);
                stack.push(next);
            }
        }
    }
    reachable
}

/// Pre-resolved post-fader and parallel pre-fader send amplifier pair for a track send bus.
#[derive(Debug, Clone, Copy)]
pub struct PrecomputedSendSlot {
    pub post_send_id: NodeId,
    pub pre_send_id: Option<NodeId>,
    pub base_gain: f32,
    pub send_bit: u32,
}

/// Pre-resolved mixer/solo/mute state for a single track or bus in [`CompiledGraph`].
#[derive(Debug, Clone)]
pub struct PrecomputedTrackSlot {
    pub name: String,
    pub root_id: NodeId,
    pub strip_or_fader_id: Option<NodeId>,
    pub phase_node_id: Option<NodeId>,
    pub is_generator: bool,
    pub is_solo_safe: bool,
    pub base_gain: f32,
    pub unmuted_gain: f32,
    pub strip_unmuted_gain: f32,
    pub is_muted: bool,
    pub is_soloed: bool,
    pub send_nodes: Vec<PrecomputedSendSlot>,
    pub transitive_ancestor_indices: Vec<usize>,
    pub transitive_descendant_indices: Vec<usize>,
    pub transitive_upstream_feeder_indices: Vec<usize>,
    pub transitive_downstream_target_indices: Vec<usize>,
}

/// Pre-resolved metadata for a single DSP node in [`CompiledGraph`].
#[derive(Debug, Clone)]
pub struct PrecomputedNodeSlot {
    pub name: String,
    pub node_id: NodeId,
    pub is_generator: bool,
    pub is_reverb: bool,
    pub is_sampler: bool,
    pub is_drum: bool,
    pub is_drum_machine: bool,
    pub drum_voice_type: Option<String>,
    pub drum_pad_index: Option<u8>,
    pub is_sub_or_bass: bool,
    pub is_melodic_lead: bool,
    pub has_graph_sample: bool,
    pub base_gain: f32,
    pub unmuted_gain: f32,
    pub is_muted: bool,
    pub parameter_aliases: &'static [(&'static str, &'static str)],
    pub valid_params: Vec<&'static str>,
    pub generator_fallback_idx: Option<usize>,
    pub companion_filter_node_id: Option<NodeId>,
    pub sample_path: String,
    pub sample_basename: String,
}

impl PrecomputedNodeSlot {
    /// Resolves `raw_param` via this module's alias table or global static intern table (`0` allocs).
    #[inline]
    #[must_use]
    pub fn resolve_static_param(&self, raw_param: &str) -> Option<&'static str> {
        let trimmed = raw_param.trim();
        self.parameter_aliases
            .iter()
            .find(|&&(alias, _)| alias.eq_ignore_ascii_case(trimmed))
            .map(|&(_, target)| target)
            .or_else(|| static_param_cow(trimmed))
    }

    /// Returns `true` when this node natively exposes `static_param` (`O(log P)`, `0` allocs).
    #[inline]
    #[must_use]
    pub fn supports_static_param(&self, static_param: &str) -> bool {
        matches!(self.valid_params.binary_search(&static_param), Ok(_idx))
    }

    /// Returns `true` when this node or its attached `<track>_filter` stage owns `static_param`.
    #[inline]
    #[must_use]
    pub fn supports_param_or_companion_filter(&self, static_param: &str) -> bool {
        self.supports_static_param(static_param)
            || (self.companion_filter_node_id.is_some()
                && matches!(
                    static_param,
                    PARAM_CUTOFF | PARAM_RESONANCE | PARAM_DRIVE | PARAM_HPF_CUTOFF
                ))
    }
}

/// Pre-resolved target parameter binding for zero-allocation live `macro` scrubbing.
#[derive(Debug, Clone)]
pub struct PrecomputedMacroTarget {
    pub node_id: NodeId,
    pub param_name: &'static str,
    pub binding: MacroTargetBinding,
    pub convert_db_to_linear: bool,
}

/// Pre-resolved performance `macro` entry.
#[derive(Debug, Clone)]
pub struct PrecomputedMacroSlot {
    pub name: String,
    pub current_value: f32,
    pub targets: Vec<PrecomputedMacroTarget>,
}

/// Pre-resolved `sample_bank` metadata entry indexed by [`crate::node_lookup::AuditionSliceVoice`].
#[derive(Debug, Clone)]
pub struct RegisteredSampleSlot {
    pub key: String,
    pub basename: String,
}

/// Complete precomputed lookup table built once per script load on [`WasmAudioRuntime`].
#[derive(Debug, Clone, Default)]
pub struct PrecomputedRuntimeLookup {
    pub tracks: Vec<PrecomputedTrackSlot>,
    pub nodes: Vec<PrecomputedNodeSlot>,
    pub macros: Vec<PrecomputedMacroSlot>,
    pub graph_samples: Vec<RegisteredSampleSlot>,
    pub punch_in_baselines: Vec<(NodeId, &'static str, f32)>,
    pub master_node_id: Option<NodeId>,
    pub master_filter_node_id: Option<NodeId>,
    pub default_lead_synth_id: Option<NodeId>,
    pub default_sub_synth_id: Option<NodeId>,
    pub default_any_melodic_id: Option<NodeId>,
    pub drum_targets: [(u8, Option<NodeId>); 7],
}

impl PrecomputedRuntimeLookup {
    /// Updates a stored punch-in parameter baseline in-place with zero allocations.
    #[inline]
    pub fn update_punch_in_baseline(
        &mut self,
        node_id: NodeId,
        param_name: &'static str,
        value: f32,
    ) {
        for &mut (nid, p_name, ref mut base_val) in &mut self.punch_in_baselines {
            if nid == node_id && p_name == param_name {
                *base_val = value;
            }
        }
    }
}

fn read_cfg_f32(cfg: &AudioNodeConfig, key: &str) -> Option<f32> {
    cfg.params
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .map(|v| v as f32)
}

fn read_cfg_bool(cfg: &AudioNodeConfig, key: &str) -> bool {
    cfg.params
        .get(key)
        .and_then(serde_json::Value::as_bool)
        .is_some_and(|flag| flag)
}

fn read_cfg_str<'a>(cfg: &'a AudioNodeConfig, key: &str) -> Option<&'a str> {
    cfg.params.get(key).and_then(serde_json::Value::as_str)
}

fn is_internal_helper_node(name: &str) -> bool {
    name.starts_with('_')
        || name.starts_with(MOD_PREFIX)
        || name.ends_with(STRIP_SUFFIX)
        || name.ends_with(FADER_SUFFIX)
        || name.ends_with(PHASE_SUFFIX)
        || name.ends_with(FILTER_SUFFIX)
        || name.contains(FX_INFIX)
        || name.contains(SEND_INFIX)
        || name.contains(PREFADER_SEND_INFIX)
}

fn is_melodic_lead_name(name: &str) -> bool {
    contains_ascii_case_insensitive(name, "lead")
        || contains_ascii_case_insensitive(name, "synth")
        || contains_ascii_case_insensitive(name, "pad")
        || contains_ascii_case_insensitive(name, "arp")
        || contains_ascii_case_insensitive(name, "chord")
        || contains_ascii_case_insensitive(name, "keys")
        || contains_ascii_case_insensitive(name, "pluck")
}

fn matches_drum_gm_name(name: &str, gm_note: u8) -> bool {
    match gm_note {
        GM_NOTE_KICK => {
            contains_ascii_case_insensitive(name, "kick")
                || contains_ascii_case_insensitive(name, "bd")
        }
        GM_NOTE_SNARE => {
            contains_ascii_case_insensitive(name, "snare")
                || contains_ascii_case_insensitive(name, "sd")
        }
        GM_NOTE_CLAP => {
            contains_ascii_case_insensitive(name, "clap")
                || contains_ascii_case_insensitive(name, "cp")
        }
        GM_NOTE_CLOSED_HAT | GM_NOTE_OPEN_HAT => {
            contains_ascii_case_insensitive(name, "hat")
                || contains_ascii_case_insensitive(name, "hh")
        }
        GM_NOTE_LOW_TOM => {
            contains_ascii_case_insensitive(name, "perc")
                || contains_ascii_case_insensitive(name, "tom")
        }
        GM_NOTE_RIDE => contains_ascii_case_insensitive(name, "ride"),
        _ => false,
    }
}

fn find_inline_chain_tail<'a>(graph: &'a CompiledGraph, start_name: &'a str) -> &'a str {
    let mut current = start_name;
    for _ in 0..graph.nodes.len().max(1) {
        let next_edge = graph.connections.iter().find(|c| {
            c.source_id == current
                && !c.is_modulation
                && c.target_param.is_none()
                && !c.target_id.starts_with('_')
                && c.target_id != NODE_MASTER
                && !c.target_id.ends_with(STRIP_SUFFIX)
                && !c.target_id.ends_with(FADER_SUFFIX)
                && !c.target_id.ends_with(PHASE_SUFFIX)
                && !c.target_id.contains(SEND_INFIX)
                && !c.target_id.contains(PREFADER_SEND_INFIX)
                && graph.nodes.get(&c.target_id).is_some_and(|n| {
                    !n.params.contains_key(BUS_MEMBERS_PARAM)
                        && graph
                            .connections
                            .iter()
                            .filter(|e| {
                                e.target_id == c.target_id
                                    && !e.is_modulation
                                    && e.target_param.is_none()
                            })
                            .count()
                            <= 1
                })
        });
        if let Some(edge) = next_edge {
            current = edge.target_id.as_str();
        } else {
            break;
        }
    }
    current
}

fn build_node_slot(
    graph: &CompiledGraph,
    name: &str,
    node_id: NodeId,
    cfg: Option<&AudioNodeConfig>,
) -> PrecomputedNodeSlot {
    let registry = tonalang::module_registry();
    let canon = cfg.map_or_else(String::new, |c| resolve_canonical_module(&c.module_type));
    let is_generator = !canon.is_empty() && is_generator_module(&canon);
    let parameter_aliases = if canon.is_empty() {
        &[][..]
    } else {
        registry.get_parameter_aliases(&canon)
    };
    let mut valid_params: Vec<&'static str> = if canon.is_empty() {
        Vec::new()
    } else {
        registry
            .get_valid_parameters(&canon)
            .into_iter()
            .filter_map(|p| static_param_cow(&p))
            .collect()
    };
    for &(_, target) in parameter_aliases {
        if let Some(interned) = static_param_cow(target) {
            valid_params.push(interned);
        }
    }
    valid_params.sort_unstable();
    valid_params.dedup();
    let is_reverb = canon.eq_ignore_ascii_case(MODULE_REVERB_NAME);
    let is_sampler = canon.eq_ignore_ascii_case(MODULE_SAMPLER);
    let is_drum_machine =
        canon.eq_ignore_ascii_case(MODULE_DRUM_MACHINE) || canon.eq_ignore_ascii_case("DrumRack");
    let is_drum = canon.eq_ignore_ascii_case(MODULE_DRUM_SYNTH_NAME) || is_drum_machine;
    let helper = is_internal_helper_node(name) || name.eq_ignore_ascii_case(NODE_MASTER);
    let is_sub_or_bass = !helper
        && (contains_ascii_case_insensitive(name, "sub")
            || contains_ascii_case_insensitive(name, "bass"));
    let is_melodic_lead = !helper && is_melodic_lead_name(name);

    let mut sample_path = String::new();
    let mut sample_basename = String::new();
    if is_sampler && let Some(c) = cfg {
        for key in SAMPLE_PARAM_KEYS {
            if let Some(raw_val) = read_cfg_str(c, key) {
                let clean = raw_val.trim().trim_start_matches('@');
                if !clean.is_empty() {
                    let base = clean.rsplit(['/', '\\']).next().unwrap_or(clean);
                    sample_path = String::from(clean);
                    sample_basename = String::from(base);
                    break;
                }
            }
        }
    }
    let has_graph_sample = !sample_path.is_empty()
        && graph.sample_buffers.keys().any(|k| {
            let kb = k.rsplit(['/', '\\']).next().unwrap_or(k.as_str());
            k.eq_ignore_ascii_case(&sample_path)
                || (!sample_basename.is_empty() && kb.eq_ignore_ascii_case(&sample_basename))
        });

    let base_gain = cfg
        .and_then(|c| read_cfg_f32(c, PARAM_GAIN))
        .filter(|&g| g > 0.0)
        .unwrap_or(1.0);
    let is_muted = cfg.is_some_and(|c| read_cfg_bool(c, PARAM_MUTED));

    let (drum_voice_type, drum_pad_index) = if is_drum_machine {
        let explicit_type = cfg.and_then(|c| {
            read_cfg_str(c, "type")
                .or_else(|| read_cfg_str(c, "drum_type"))
                .map(|raw| raw.trim().trim_start_matches('#').to_ascii_lowercase())
                .filter(|s| !s.is_empty())
        });
        let pad_idx = explicit_type
            .as_deref()
            .map(|t| tonalang::audio_engine_bridge::drum_params::drum_type_to_pad_index(t) as u8);
        (explicit_type, pad_idx)
    } else {
        (None, None)
    };

    PrecomputedNodeSlot {
        name: String::from(name),
        node_id,
        is_generator,
        is_reverb,
        is_sampler,
        is_drum,
        is_drum_machine,
        drum_voice_type,
        drum_pad_index,
        is_sub_or_bass,
        is_melodic_lead,
        has_graph_sample,
        base_gain,
        unmuted_gain: base_gain,
        is_muted,
        parameter_aliases,
        valid_params,
        generator_fallback_idx: None,
        companion_filter_node_id: None,
        sample_path,
        sample_basename,
    }
}

fn build_punch_in_baselines(
    graph: &CompiledGraph,
    nodes: &[PrecomputedNodeSlot],
) -> Vec<(NodeId, &'static str, f32)> {
    let mut baselines: Vec<(NodeId, &'static str, f32)> = Vec::with_capacity(nodes.len() * 10);
    for slot in nodes {
        let cfg = graph.nodes.get(&slot.name);
        if let Some(c) = cfg {
            for (p_name, p_val) in &c.params {
                if let Some(v) = p_val.as_f64()
                    && let Some(static_p) = static_param_cow(p_name)
                    && !baselines
                        .iter()
                        .any(|&(nid, sp, _)| nid == slot.node_id && sp == static_p)
                {
                    baselines.push((slot.node_id, static_p, v as f32));
                }
            }
        }
        for (fallback_param, fallback_val) in [
            (PARAM_CUTOFF, PUNCH_DEFAULT_CUTOFF_HZ),
            (PARAM_RESONANCE, PUNCH_DEFAULT_RESONANCE),
            (PARAM_HPF_CUTOFF, PUNCH_DEFAULT_HPF_HZ),
            (PARAM_TIME, PUNCH_DEFAULT_TIME_SECS),
            (PARAM_FEEDBACK, PUNCH_DEFAULT_FEEDBACK),
            (PARAM_MIX, PUNCH_DEFAULT_MIX),
            (PARAM_FREEZE, PUNCH_DEFAULT_FREEZE),
            (PARAM_DRIVE, PUNCH_DEFAULT_DRIVE),
            (PARAM_RELEASE, PUNCH_DEFAULT_RELEASE_SECS),
        ] {
            if !baselines
                .iter()
                .any(|&(nid, sp, _)| nid == slot.node_id && sp == fallback_param)
            {
                let initial = cfg
                    .and_then(|c| read_cfg_f32(c, fallback_param))
                    .unwrap_or(fallback_val);
                baselines.push((slot.node_id, fallback_param, initial));
            }
        }
    }
    baselines
}

impl WasmAudioRuntime {
    pub(crate) fn sync_registered_samples_from_bank(&mut self) {
        for key in self.runtime.sample_bank.keys() {
            let trimmed = key.trim().trim_start_matches('@');
            let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
            if !self
                .registered_samples
                .iter()
                .any(|s| s.key.eq_ignore_ascii_case(key))
            {
                self.registered_samples.push(RegisteredSampleSlot {
                    key: key.clone(),
                    basename: String::from(base),
                });
            }
        }
    }

    /// Rebuilds the zero-allocation [`PrecomputedRuntimeLookup`] table after loading or reloading a graph.
    pub(crate) fn rebuild_precomputed_lookup(&mut self, source: &str) {
        let previously_soloed: Vec<String> = self
            .lookup
            .tracks
            .iter()
            .filter(|t| t.is_soloed)
            .map(|t| t.name.clone())
            .collect();

        self.sync_registered_samples_from_bank();
        let Some(ref graph) = self.runtime.current_graph else {
            self.lookup = PrecomputedRuntimeLookup::default();
            return;
        };

        let mut ordered_names: Vec<String> = self.runtime.name_to_node_id.keys().cloned().collect();
        ordered_names.sort_unstable();

        let mut nodes = Vec::with_capacity(ordered_names.len());
        for name in &ordered_names {
            if let Some(&node_id) = self.runtime.name_to_node_id.get(name) {
                nodes.push(build_node_slot(graph, name, node_id, graph.nodes.get(name)));
            }
        }

        for i in 0..nodes.len() {
            let filter_key = format!("{}{FILTER_SUFFIX}", nodes[i].name);
            nodes[i].companion_filter_node_id =
                self.runtime.name_to_node_id.get(&filter_key).copied();
            if !nodes[i].is_generator && !nodes[i].name.eq_ignore_ascii_case(NODE_MASTER) {
                let src_key = format!("{}{SRC_SUFFIX}", nodes[i].name);
                let explicit_src_idx = nodes.iter().position(|cand| {
                    cand.is_generator
                        && (cand.name == src_key || cand.name.eq_ignore_ascii_case(&src_key))
                });
                let root_gen_idx = explicit_src_idx.or_else(|| {
                    let root_name =
                        find_root_generator_ref(&nodes[i].name, &graph.nodes, &graph.connections);
                    (root_name != nodes[i].name).then(|| {
                        nodes
                            .iter()
                            .position(|cand| cand.is_generator && cand.name == root_name)
                    })?
                });
                nodes[i].generator_fallback_idx = root_gen_idx;
            }
        }

        let master_node_id = self.runtime.name_to_node_id.get(NODE_MASTER).copied();
        let master_filter_node_id = nodes
            .iter()
            .find(|n| {
                contains_ascii_case_insensitive(&n.name, "filt")
                    || contains_ascii_case_insensitive(&n.name, "lpf")
                    || contains_ascii_case_insensitive(&n.name, "vcf")
            })
            .map(|n| n.node_id);

        let resolve_gen_id = |n: &PrecomputedNodeSlot| -> Option<NodeId> {
            if n.is_generator {
                Some(n.node_id)
            } else {
                n.generator_fallback_idx.map(|gi| nodes[gi].node_id)
            }
        };
        let default_sub_synth_id = nodes
            .iter()
            .filter(|n| n.is_sub_or_bass)
            .find_map(resolve_gen_id);
        let default_lead_synth_id = nodes
            .iter()
            .filter(|n| n.is_melodic_lead)
            .find_map(resolve_gen_id);
        let default_any_melodic_id = nodes
            .iter()
            .filter(|n| n.name != NODE_MASTER && !is_internal_helper_node(&n.name) && !n.is_drum)
            .find_map(resolve_gen_id);

        let first_drum_machine_id = nodes.iter().find(|n| n.is_drum_machine).map(|n| n.node_id);
        let mut drum_targets = [(0_u8, None); 7];
        for (idx, &gm_note) in DRUM_TARGET_GM_NOTES.iter().enumerate() {
            let named_hit = nodes
                .iter()
                .filter(|n| {
                    !is_internal_helper_node(&n.name) && matches_drum_gm_name(&n.name, gm_note)
                })
                .find_map(|n| {
                    if n.is_drum {
                        Some(n.node_id)
                    } else {
                        n.generator_fallback_idx
                            .filter(|&gi| nodes[gi].is_drum)
                            .map(|gi| nodes[gi].node_id)
                    }
                });
            drum_targets[idx] = (gm_note, named_hit.or(first_drum_machine_id));
        }

        let tracks = self.build_precomputed_tracks(graph, &ordered_names, &previously_soloed);
        let macros = self.build_precomputed_macros(graph, source);
        let punch_in_baselines = build_punch_in_baselines(graph, &nodes);
        let mut graph_samples = Vec::with_capacity(graph.sample_buffers.len());
        for key in graph.sample_buffers.keys() {
            let trimmed = key.trim().trim_start_matches('@');
            let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
            graph_samples.push(RegisteredSampleSlot {
                key: key.clone(),
                basename: String::from(base),
            });
        }
        graph_samples.sort_unstable_by(|a, b| a.key.cmp(&b.key));

        let node_count = nodes.len().max(1);
        let scratch_cap =
            (node_count * MIDI_SCRATCH_EVENTS_PER_NODE).max(MIN_SINGLE_MIDI_SCRATCH_CAP);
        let scratch = &mut self.runtime.context.state.single_midi_scratch;
        if scratch.capacity() < scratch_cap {
            scratch.reserve(scratch_cap.saturating_sub(scratch.len()));
        }
        self.runtime
            .context
            .state
            .pool
            .ensure_warm((node_count * 4).max(MIN_POOL_WARM_BUFFERS));
        self.runtime
            .context
            .state
            .compute_active_nodes_for_subsystems();

        self.lookup = PrecomputedRuntimeLookup {
            tracks,
            nodes,
            macros,
            graph_samples,
            punch_in_baselines,
            master_node_id,
            master_filter_node_id,
            default_lead_synth_id,
            default_sub_synth_id,
            default_any_melodic_id,
            drum_targets,
        };
    }

    fn build_precomputed_tracks(
        &self,
        graph: &CompiledGraph,
        ordered_names: &[String],
        previously_soloed: &[String],
    ) -> Vec<PrecomputedTrackSlot> {
        let mut tracks = Vec::new();
        let mut send_bus_pairs: Vec<(usize, String)> = Vec::new();
        let mut folder_bus_members: Vec<(usize, Vec<String>)> = Vec::new();
        let mut is_folder_bus_slot: Vec<bool> = Vec::new();

        for name in ordered_names {
            if name == NODE_MASTER
                || name.eq_ignore_ascii_case(NODE_MASTER)
                || name.starts_with('_')
                || name.ends_with(STRIP_SUFFIX)
                || name.ends_with(FADER_SUFFIX)
                || name.ends_with(PHASE_SUFFIX)
                || name.contains(FX_INFIX)
                || name.contains(SEND_INFIX)
                || name.contains(PREFADER_SEND_INFIX)
            {
                continue;
            }
            let Some(&root_id) = self.runtime.name_to_node_id.get(name) else {
                continue;
            };
            let cfg = graph.nodes.get(name);
            let canon = cfg.map_or_else(String::new, |c| resolve_canonical_module(&c.module_type));
            let is_gen = !canon.is_empty() && is_generator_module(&canon);
            let tail_name = find_inline_chain_tail(graph, name);
            let fader_key = format!("{name}{FADER_SUFFIX}");
            let strip_key = format!("{name}{STRIP_SUFFIX}");
            let tail_fader_key = format!("{tail_name}{FADER_SUFFIX}");
            let tail_strip_key = format!("{tail_name}{STRIP_SUFFIX}");
            let strip_name_and_id = self
                .runtime
                .name_to_node_id
                .get(&fader_key)
                .map(|&id| (fader_key.as_str(), id))
                .or_else(|| {
                    self.runtime
                        .name_to_node_id
                        .get(&strip_key)
                        .map(|&id| (strip_key.as_str(), id))
                })
                .or_else(|| {
                    self.runtime
                        .name_to_node_id
                        .get(&tail_fader_key)
                        .map(|&id| (tail_fader_key.as_str(), id))
                })
                .or_else(|| {
                    self.runtime
                        .name_to_node_id
                        .get(&tail_strip_key)
                        .map(|&id| (tail_strip_key.as_str(), id))
                });

            let bus_members_arr = cfg
                .and_then(|c| c.params.get(BUS_MEMBERS_PARAM))
                .and_then(serde_json::Value::as_array);
            let is_bus_node = bus_members_arr.is_some();
            if !is_gen && !is_bus_node && strip_name_and_id.is_none() {
                continue;
            }
            let member_names: Vec<String> = match bus_members_arr {
                Some(arr) => arr
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect(),
                None => Vec::new(),
            };
            let is_folder_bus = !member_names.is_empty();

            let root_gain = cfg
                .and_then(|c| read_cfg_f32(c, PARAM_GAIN))
                .filter(|&g| g > 0.0)
                .unwrap_or(1.0);
            let strip_gain = strip_name_and_id
                .and_then(|(sname, _)| graph.nodes.get(sname))
                .and_then(|scfg| read_cfg_f32(scfg, PARAM_GAIN))
                .filter(|&g| g > 0.0)
                .unwrap_or(1.0);
            let is_muted = cfg.is_some_and(|c| read_cfg_bool(c, PARAM_MUTED))
                || strip_name_and_id
                    .and_then(|(sname, _)| graph.nodes.get(sname))
                    .is_some_and(|scfg| read_cfg_bool(scfg, PARAM_MUTED));

            let phase_key = format!("{name}{PHASE_SUFFIX}");
            let phase_node_id = self.runtime.name_to_node_id.get(&phase_key).copied();
            let send_prefix = format!("{name}{SEND_INFIX}");
            let mut send_nodes = Vec::new();
            let slot_idx = tracks.len();
            for s_key in ordered_names {
                if let Some(bus_suffix) = s_key.strip_prefix(&send_prefix)
                    && !s_key.contains(PREFADER_SEND_INFIX)
                    && let Some(&send_tid) = self.runtime.name_to_node_id.get(s_key)
                {
                    let pre_key = format!("{name}{PREFADER_SEND_INFIX}{bus_suffix}");
                    let pre_send_id = self.runtime.name_to_node_id.get(&pre_key).copied();
                    let post_gain = graph
                        .nodes
                        .get(s_key)
                        .and_then(|sc| read_cfg_f32(sc, PARAM_GAIN))
                        .unwrap_or(0.0);
                    let pre_gain = graph
                        .nodes
                        .get(&pre_key)
                        .and_then(|sc| read_cfg_f32(sc, PARAM_GAIN))
                        .unwrap_or(0.0);
                    let s_gain = post_gain.max(pre_gain);
                    let resolved_gain = if s_gain > 0.0 { s_gain } else { 1.0 };
                    let send_bit =
                        send_bus_name_to_bit(bus_suffix).unwrap_or(send_nodes.len() as u32);
                    send_nodes.push(PrecomputedSendSlot {
                        post_send_id: send_tid,
                        pre_send_id,
                        base_gain: resolved_gain,
                        send_bit,
                    });
                    send_bus_pairs.push((slot_idx, String::from(bus_suffix)));
                }
            }

            let is_soloed = previously_soloed
                .iter()
                .any(|prev| prev.eq_ignore_ascii_case(name));
            let is_solo_safe =
                !is_folder_bus && (is_return_bus_name(name) || (is_bus_node && !is_gen));

            if is_folder_bus {
                folder_bus_members.push((slot_idx, member_names));
            }
            is_folder_bus_slot.push(is_folder_bus);

            tracks.push(PrecomputedTrackSlot {
                name: name.clone(),
                root_id,
                strip_or_fader_id: strip_name_and_id.map(|(_, id)| id),
                phase_node_id,
                is_generator: is_gen,
                is_solo_safe,
                base_gain: root_gain,
                unmuted_gain: root_gain,
                strip_unmuted_gain: strip_gain,
                is_muted,
                is_soloed,
                send_nodes,
                transitive_ancestor_indices: Vec::new(),
                transitive_descendant_indices: Vec::new(),
                transitive_upstream_feeder_indices: Vec::new(),
                transitive_downstream_target_indices: Vec::new(),
            });
        }

        let track_count = tracks.len();
        let find_slot_idx = |target_name: &str, slots: &[PrecomputedTrackSlot]| -> Option<usize> {
            slots
                .iter()
                .position(|t| t.name.eq_ignore_ascii_case(target_name))
        };

        let mut parent_of: Vec<Option<usize>> = vec![None; track_count];
        let mut downstream_adj: Vec<Vec<usize>> = vec![Vec::new(); track_count];
        let mut upstream_adj: Vec<Vec<usize>> = vec![Vec::new(); track_count];

        for (bus_idx, members) in folder_bus_members {
            for member_name in members {
                if let Some(child_idx) = find_slot_idx(&member_name, &tracks)
                    && child_idx != bus_idx
                {
                    parent_of[child_idx] = Some(bus_idx);
                    if !downstream_adj[child_idx].contains(&bus_idx) {
                        downstream_adj[child_idx].push(bus_idx);
                    }
                    if !upstream_adj[bus_idx].contains(&child_idx) {
                        upstream_adj[bus_idx].push(child_idx);
                    }
                }
            }
        }

        for (src_idx, bus_name) in send_bus_pairs {
            if let Some(dst_idx) = find_slot_idx(&bus_name, &tracks)
                && dst_idx != src_idx
            {
                if !downstream_adj[src_idx].contains(&dst_idx) {
                    downstream_adj[src_idx].push(dst_idx);
                }
                if !upstream_adj[dst_idx].contains(&src_idx) {
                    upstream_adj[dst_idx].push(src_idx);
                }
                if !tracks[dst_idx].is_generator && !is_folder_bus_slot[dst_idx] {
                    tracks[dst_idx].is_solo_safe = true;
                }
            }
        }

        for idx in 0..track_count {
            let mut ancestors = Vec::new();
            let mut cursor = parent_of[idx];
            let mut steps = 0usize;
            while let Some(parent_idx) = cursor {
                if steps >= track_count || parent_idx == idx || ancestors.contains(&parent_idx) {
                    break;
                }
                steps += 1;
                ancestors.push(parent_idx);
                cursor = parent_of[parent_idx];
            }
            tracks[idx].transitive_ancestor_indices = ancestors;
            tracks[idx].transitive_downstream_target_indices =
                collect_bfs_indices(idx, &downstream_adj);
            tracks[idx].transitive_upstream_feeder_indices =
                collect_bfs_indices(idx, &upstream_adj);
        }

        for idx in 0..track_count {
            let mut descendants = Vec::new();
            for (other_idx, other_slot) in tracks.iter().enumerate() {
                if other_idx != idx && other_slot.transitive_ancestor_indices.contains(&idx) {
                    descendants.push(other_idx);
                }
            }
            tracks[idx].transitive_descendant_indices = descendants;
        }

        tracks
    }

    fn build_precomputed_macros(
        &self,
        graph: &CompiledGraph,
        source: &str,
    ) -> Vec<PrecomputedMacroSlot> {
        let registry = tonalang::module_registry();
        let mut ordered_macro_names: Vec<&String> = self.runtime.macro_bindings.keys().collect();
        ordered_macro_names.sort_unstable();

        let mut macro_slots = Vec::with_capacity(ordered_macro_names.len());
        for macro_name in ordered_macro_names {
            let Some(bindings) = self.runtime.macro_bindings.get(macro_name) else {
                continue;
            };
            let current_value = extract_macro_initial_value(source, macro_name);
            let mut targets = Vec::with_capacity(bindings.len());
            for binding in bindings {
                let Some(&node_id) = self.runtime.name_to_node_id.get(&binding.target_node) else {
                    continue;
                };
                let canon = graph
                    .nodes
                    .get(&binding.target_node)
                    .map_or_else(String::new, |c| resolve_canonical_module(&c.module_type));
                let resolved_p = if canon.is_empty() {
                    binding.target_param.clone()
                } else {
                    registry.resolve_parameter_name(&canon, &binding.target_param)
                };
                let Some(static_p) = static_param_cow(&resolved_p) else {
                    continue;
                };
                let is_db_port = !canon.is_empty()
                    && registry
                        .get_parameter_definition(&canon, &binding.target_param)
                        .is_some_and(|def| def.unit_kind() == ParamUnit::Decibels);
                let convert_db_to_linear =
                    binding.scaling == MacroScalingKind::Decibels && !is_db_port;
                targets.push(PrecomputedMacroTarget {
                    node_id,
                    param_name: static_p,
                    binding: binding.clone(),
                    convert_db_to_linear,
                });
            }
            macro_slots.push(PrecomputedMacroSlot {
                name: macro_name.clone(),
                current_value,
                targets,
            });
        }
        macro_slots
    }
}

fn extract_macro_initial_value(source: &str, target_macro: &str) -> f32 {
    const MACRO_DECL_PREFIX: &str = "macro ";
    for line in source.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(MACRO_DECL_PREFIX) else {
            continue;
        };
        let Some((lhs, rhs)) = rest.split_once('=') else {
            continue;
        };
        if lhs.trim() != target_macro {
            continue;
        }
        let val_token = rhs
            .split_once('{')
            .map_or(rhs, |(before_brace, _)| before_brace)
            .trim();
        match val_token.parse::<f32>() {
            Ok(parsed) if parsed.is_finite() => return parsed.clamp(0.0, 1.0),
            Ok(_) => return DEFAULT_MACRO_VALUE,
            Err(parse_err) => {
                audio_engine::logging::debug!(
                    "[tonband_wasm] macro '{target_macro}' uses expression initial value '{val_token}' ({parse_err}); defaulting to {DEFAULT_MACRO_VALUE}"
                );
            }
        }
    }
    DEFAULT_MACRO_VALUE
}
