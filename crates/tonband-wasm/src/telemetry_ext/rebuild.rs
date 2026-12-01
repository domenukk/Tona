//! Off-real-time topology indexing for extended per-track peak, dynamics GR, modulation arc,
//! post-EQ spectrum, and active source-span telemetry.

use audio_engine::{graph::NodeId, track::TrackOutputRouting};
use tonalang::{
    audio_engine_bridge::resolve_canonical_module,
    types::{
        CompiledGraph,
        constants::{NODE_MASTER, PARAM_DURATION_BEATS},
    },
};

use super::{
    CompressorGrSlot, DynamicsNodeKind, ModRouteSlot, PrecomputedSourceSpan, TELEM_MAX_COMP_SLOTS,
    TELEM_MAX_MOD_ARCS, TELEM_MAX_TRACK_METERS, TrackMeterSlot, is_return_bus_name,
    send_bus_name_to_bit,
};
use crate::{
    WasmAudioRuntime,
    constants::{
        BUS_MEMBERS_PARAM, FADER_SUFFIX, FX_INFIX, PHASE_SUFFIX, PREFADER_SEND_INFIX, SEND_INFIX,
        STRIP_SUFFIX,
    },
};

const SYNTHETIC_TELEM_TAP_BASE: usize = 10_000;
const DEFAULT_SPAN_DURATION_BEATS: f64 = 0.25;
const DEFAULT_MOD_DEPTH: f32 = 0.5;
const DEFAULT_MOD_BASE: f32 = 0.5;
const MOD_MATRIX_SOURCE_ID: &str = "mod_matrix";
const PARAM_DEPTH: &str = "depth";
const PARAM_GAIN_KEY: &str = "gain";

struct TrackMeterBuildInput<'a> {
    graph: &'a CompiledGraph,
    source: &'a str,
    track_name: &'a str,
    root_node_id: NodeId,
    meter_node_id: NodeId,
    is_return: bool,
}

const fn classify_dynamics_module(canonical: &str) -> Option<DynamicsNodeKind> {
    if canonical.eq_ignore_ascii_case("Compressor") {
        Some(DynamicsNodeKind::Compressor)
    } else if canonical.eq_ignore_ascii_case("Limiter") {
        Some(DynamicsNodeKind::Limiter)
    } else if canonical.eq_ignore_ascii_case("MultibandComp")
        || canonical.eq_ignore_ascii_case("MultibandCompressor")
    {
        Some(DynamicsNodeKind::MultibandComp)
    } else if canonical.eq_ignore_ascii_case("MasterBus") {
        Some(DynamicsNodeKind::MasterBus)
    } else {
        None
    }
}

const fn is_eq_canonical(canonical: &str) -> bool {
    canonical.eq_ignore_ascii_case("Eq")
        || canonical.eq_ignore_ascii_case("ParametricEq")
        || canonical.eq_ignore_ascii_case("DynamicEq")
        || canonical.eq_ignore_ascii_case("LinearPhaseEq")
        || canonical.eq_ignore_ascii_case("DjEq")
}

const fn is_stereo_width_canonical(canonical: &str) -> bool {
    canonical.eq_ignore_ascii_case("StereoImager")
        || canonical.eq_ignore_ascii_case("StereoWidener")
        || canonical.eq_ignore_ascii_case("MidSide")
        || canonical.eq_ignore_ascii_case("MonoMaker")
}

fn is_internal_non_fx_stage(name: &str) -> bool {
    name.starts_with('_')
        || name == NODE_MASTER
        || name.ends_with(STRIP_SUFFIX)
        || name.ends_with(FADER_SUFFIX)
        || name.ends_with(PHASE_SUFFIX)
        || name.contains(SEND_INFIX)
        || name.contains(PREFADER_SEND_INFIX)
}

fn collect_track_fx_chain_names(graph: &CompiledGraph, root_name: &str) -> Vec<String> {
    let mut chain = Vec::new();
    let mut current = root_name;
    let max_hops = graph.nodes.len().max(1);
    for _ in 0..max_hops {
        let next = graph.connections.iter().find(|c| {
            c.source_id == current
                && !c.is_modulation
                && c.target_param.is_none()
                && !is_internal_non_fx_stage(&c.target_id)
                && !is_return_bus_name(&c.target_id)
                && !chain.iter().any(|seen: &String| seen == &c.target_id)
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
        if let Some(edge) = next {
            chain.push(edge.target_id.clone());
            current = edge.target_id.as_str();
        } else {
            break;
        }
    }
    chain
}

fn collect_return_bus_candidates<'a>(
    node_names: impl Iterator<Item = &'a String>,
    seen_track_names: &[String],
) -> Vec<String> {
    let mut candidates = Vec::new();
    for name in node_names {
        if is_return_bus_name(name)
            && !name.ends_with(STRIP_SUFFIX)
            && !name.ends_with(FADER_SUFFIX)
            && !name.ends_with(PHASE_SUFFIX)
            && !name.contains(SEND_INFIX)
            && !name.contains(PREFADER_SEND_INFIX)
            && !name.contains(FX_INFIX)
            && !seen_track_names
                .iter()
                .any(|seen| seen.eq_ignore_ascii_case(name))
        {
            candidates.push(name.clone());
        }
    }
    candidates.sort_unstable();
    candidates
}

fn collect_precomputed_source_spans(
    graph: &CompiledGraph,
    out: &mut Vec<PrecomputedSourceSpan>,
    prefix_max_until: &mut Vec<f64>,
) {
    for ev in &graph.events {
        if !ev.is_onset() || ev.source_spans.is_empty() {
            continue;
        }
        let dur = ev
            .params
            .get(PARAM_DURATION_BEATS)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(DEFAULT_SPAN_DURATION_BEATS);
        let start_beat = ev.time_in_beats;
        let until_beat = start_beat + dur;
        if until_beat <= start_beat || !start_beat.is_finite() || !until_beat.is_finite() {
            continue;
        }
        for span in &ev.source_spans {
            if span.end_byte > span.start_byte {
                out.push(PrecomputedSourceSpan {
                    start_beat,
                    until_beat,
                    start_byte: span.start_byte.min(u32::MAX as usize) as u32,
                    end_byte: span.end_byte.min(u32::MAX as usize) as u32,
                });
            }
        }
    }
    out.sort_by(|a, b| {
        a.start_beat
            .total_cmp(&b.start_beat)
            .then_with(|| a.until_beat.total_cmp(&b.until_beat))
            .then_with(|| a.start_byte.cmp(&b.start_byte))
            .then_with(|| a.end_byte.cmp(&b.end_byte))
    });
    prefix_max_until.clear();
    if prefix_max_until.capacity() < out.len() {
        prefix_max_until.reserve(out.len() - prefix_max_until.capacity());
    }
    let mut running_max = f64::NEG_INFINITY;
    for span in out.iter() {
        if span.until_beat > running_max {
            running_max = span.until_beat;
        }
        prefix_max_until.push(running_max);
    }
}

impl WasmAudioRuntime {
    /// Rebuilds precomputed extended telemetry taps, compressor GR slots, modulation routes,
    /// and sorted source spans off the real-time audio thread after loading a graph.
    pub(crate) fn rebuild_telemetry_ext(&mut self, source: &str) {
        let prev_selected_name = self
            .telemetry_ext
            .selected_eq_track_idx
            .and_then(|idx| self.telemetry_ext.track_meters.get(idx))
            .map(|slot| slot.name.clone());

        self.telemetry_ext.track_meters.clear();
        self.telemetry_ext.compressor_slots.clear();
        self.telemetry_ext.mod_routes.clear();
        self.telemetry_ext.precomputed_spans.clear();
        self.telemetry_ext.span_prefix_max_until.clear();
        self.telemetry_ext.selected_eq_track_idx = None;
        self.telemetry_ext.eq_fft_ring.fill(0.0);
        self.telemetry_ext.eq_fft_write_pos = 0;

        let Some(ref graph) = self.runtime.current_graph else {
            return;
        };

        let mut extra_tap_nodes: Vec<NodeId> = Vec::new();
        let mut seen_track_names: Vec<String> = Vec::new();

        for (track_name, final_node_id) in &self.runtime.mixer_track_outputs {
            if self.telemetry_ext.track_meters.len() >= TELEM_MAX_TRACK_METERS {
                break;
            }
            let Some(&root_id) = self.runtime.name_to_node_id.get(track_name) else {
                continue;
            };
            seen_track_names.push(track_name.clone());
            let slot = build_track_meter_slot(
                &TrackMeterBuildInput {
                    graph,
                    source,
                    track_name,
                    root_node_id: root_id,
                    meter_node_id: *final_node_id,
                    is_return: is_return_bus_name(track_name),
                },
                |name| self.runtime.name_to_node_id.get(name).copied(),
                &mut self.telemetry_ext.compressor_slots,
                &mut extra_tap_nodes,
            );
            self.telemetry_ext.track_meters.push(slot);
        }

        let return_candidates =
            collect_return_bus_candidates(self.runtime.name_to_node_id.keys(), &seen_track_names);
        for ret_name in return_candidates {
            if self.telemetry_ext.track_meters.len() >= TELEM_MAX_TRACK_METERS {
                break;
            }
            let Some(&root_id) = self.runtime.name_to_node_id.get(&ret_name) else {
                continue;
            };
            let strip_key = format!("{ret_name}{STRIP_SUFFIX}");
            let fader_key = format!("{ret_name}{FADER_SUFFIX}");
            let fx_names = collect_track_fx_chain_names(graph, &ret_name);
            let tail_id = fx_names
                .last()
                .and_then(|n| self.runtime.name_to_node_id.get(n))
                .copied()
                .unwrap_or(root_id);
            let meter_node_id = self
                .runtime
                .name_to_node_id
                .get(&strip_key)
                .or_else(|| self.runtime.name_to_node_id.get(&fader_key))
                .copied()
                .unwrap_or(tail_id);
            extra_tap_nodes.push(meter_node_id);
            let slot = build_track_meter_slot(
                &TrackMeterBuildInput {
                    graph,
                    source,
                    track_name: &ret_name,
                    root_node_id: root_id,
                    meter_node_id,
                    is_return: true,
                },
                |name| self.runtime.name_to_node_id.get(name).copied(),
                &mut self.telemetry_ext.compressor_slots,
                &mut extra_tap_nodes,
            );
            self.telemetry_ext.track_meters.push(slot);
        }

        if self.telemetry_ext.compressor_slots.len() < TELEM_MAX_COMP_SLOTS
            && let Some(&master_id) = self.runtime.name_to_node_id.get(NODE_MASTER)
            && let Some(cfg) = graph.nodes.get(NODE_MASTER)
        {
            let canon = resolve_canonical_module(&cfg.module_type);
            if let Some(kind) = classify_dynamics_module(&canon) {
                self.telemetry_ext.compressor_slots.push(CompressorGrSlot {
                    slot_key: String::from(NODE_MASTER),
                    track_id: String::from(NODE_MASTER),
                    slot_index: 0,
                    node_name: String::from(NODE_MASTER),
                    node_id: master_id,
                    dense_id: None,
                    kind,
                });
            }
        }

        self.rebuild_modulation_routes_inner(&mut extra_tap_nodes);
        if let Some(ref g) = self.runtime.current_graph {
            collect_precomputed_source_spans(
                g,
                &mut self.telemetry_ext.precomputed_spans,
                &mut self.telemetry_ext.span_prefix_max_until,
            );
        }
        self.register_extra_tap_nodes(&extra_tap_nodes);
        self.refresh_cached_telemetry_dense_ids();
        self.restore_selected_eq_track(prev_selected_name.as_deref());
    }

    fn refresh_cached_telemetry_dense_ids(&mut self) {
        let map = &self.runtime.context.state.node_id_to_dense;
        for slot in &mut self.telemetry_ext.track_meters {
            slot.meter_dense_id = map.get(&slot.meter_node_id).copied();
            slot.eq_tap_dense_id = map.get(&slot.eq_tap_node_id).copied();
        }
        for comp in &mut self.telemetry_ext.compressor_slots {
            comp.dense_id = map.get(&comp.node_id).copied();
        }
        for route in &mut self.telemetry_ext.mod_routes {
            route.source_dense_id = route.source_node_id.and_then(|nid| map.get(&nid).copied());
        }
    }

    fn rebuild_modulation_routes_inner(&mut self, extra_tap_nodes: &mut Vec<NodeId>) {
        let Some(ref graph) = self.runtime.current_graph else {
            return;
        };
        for binding in &self.runtime.modulation_bindings {
            if self.telemetry_ext.mod_routes.len() >= TELEM_MAX_MOD_ARCS {
                break;
            }
            let Some(target_node_id) = self
                .runtime
                .name_to_node_id
                .get(&binding.node_name)
                .copied()
            else {
                continue;
            };
            self.telemetry_ext.mod_routes.push(ModRouteSlot {
                source_id: String::from(MOD_MATRIX_SOURCE_ID),
                target_node: binding.node_name.clone(),
                target_track: binding.node_name.clone(),
                target_param: binding.param_name.clone(),
                source_node_id: None,
                source_dense_id: None,
                target_node_id,
                depth: 1.0,
                base_value: binding.base_normalized,
            });
        }
        for conn in &graph.connections {
            if self.telemetry_ext.mod_routes.len() >= TELEM_MAX_MOD_ARCS {
                break;
            }
            if !conn.is_modulation {
                continue;
            }
            let Some(ref target_param) = conn.target_param else {
                continue;
            };
            let Some(&target_node_id) = self.runtime.name_to_node_id.get(&conn.target_id) else {
                continue;
            };
            let source_node_id = self.runtime.name_to_node_id.get(&conn.source_id).copied();
            if let Some(src_nid) = source_node_id {
                extra_tap_nodes.push(src_nid);
            }
            let target_track = self
                .telemetry_ext
                .track_meters
                .iter()
                .find(|t| {
                    t.root_node_id == target_node_id || t.fx_chain_nodes.contains(&target_node_id)
                })
                .map_or_else(|| conn.target_id.clone(), |t| t.name.clone());
            let depth = graph
                .nodes
                .get(&conn.source_id)
                .and_then(|c| {
                    c.params
                        .get(PARAM_DEPTH)
                        .or_else(|| c.params.get(PARAM_GAIN_KEY))
                })
                .and_then(serde_json::Value::as_f64)
                .map_or(DEFAULT_MOD_DEPTH, |v| (v as f32).clamp(-1.0, 1.0));
            self.telemetry_ext.mod_routes.push(ModRouteSlot {
                source_id: conn.source_id.clone(),
                target_node: conn.target_id.clone(),
                target_track,
                target_param: target_param.clone(),
                source_node_id,
                source_dense_id: None,
                target_node_id,
                depth,
                base_value: DEFAULT_MOD_BASE,
            });
        }
    }

    fn register_extra_tap_nodes(&mut self, extra_tap_nodes: &[NodeId]) {
        let mut next_synth_id = SYNTHETIC_TELEM_TAP_BASE;
        let state = &mut self.runtime.context.state;
        for &node_id in extra_tap_nodes {
            if !state.track_output_nodes.values().any(|&id| id == node_id) {
                state.track_output_nodes.insert(next_synth_id, node_id);
                state
                    .track_output_routings
                    .insert(next_synth_id, TrackOutputRouting::DirectToDisk(node_id));
                next_synth_id += 1;
            }
        }
        let needed_cap = state.track_output_nodes.len();
        if self.runtime.retained_mixer_buffers.capacity() < needed_cap {
            let extra = needed_cap - self.runtime.retained_mixer_buffers.capacity();
            self.runtime.retained_mixer_buffers.reserve(extra);
        }
        state.pending_rebuild = true;
    }

    fn restore_selected_eq_track(&mut self, prev_selected_name: Option<&str>) {
        self.telemetry_ext.selected_eq_track_idx = prev_selected_name
            .and_then(|prev| {
                self.telemetry_ext
                    .track_meters
                    .iter()
                    .position(|t| t.name.eq_ignore_ascii_case(prev))
            })
            .or_else(|| {
                self.telemetry_ext
                    .track_meters
                    .iter()
                    .position(|t| !t.is_return)
            })
            .or_else(|| (!self.telemetry_ext.track_meters.is_empty()).then_some(0));
    }
}

fn build_track_meter_slot(
    input: &TrackMeterBuildInput<'_>,
    lookup_node: impl Fn(&str) -> Option<NodeId>,
    compressor_slots: &mut Vec<CompressorGrSlot>,
    extra_tap_nodes: &mut Vec<NodeId>,
) -> TrackMeterSlot {
    let graph = input.graph;
    let source = input.source;
    let track_name = input.track_name;
    let root_node_id = input.root_node_id;
    let meter_node_id = input.meter_node_id;
    let fx_names = collect_track_fx_chain_names(graph, track_name);
    let mut fx_chain_nodes = Vec::with_capacity(fx_names.len());
    let mut eq_tap_node_id = meter_node_id;
    let mut stereo_width_node_id = None;

    for (fx_idx, fx_name) in fx_names.iter().enumerate() {
        let Some(fx_nid) = lookup_node(fx_name) else {
            continue;
        };
        fx_chain_nodes.push(fx_nid);
        let slot_index = fx_idx + 1;
        if let Some(cfg) = graph.nodes.get(fx_name) {
            let canon = resolve_canonical_module(&cfg.module_type);
            if is_eq_canonical(&canon) {
                eq_tap_node_id = fx_nid;
                extra_tap_nodes.push(fx_nid);
            }
            if is_stereo_width_canonical(&canon) {
                stereo_width_node_id = Some(fx_nid);
            }
            if compressor_slots.len() < TELEM_MAX_COMP_SLOTS
                && let Some(kind) = classify_dynamics_module(&canon)
            {
                compressor_slots.push(CompressorGrSlot {
                    slot_key: format!("{track_name}{FX_INFIX}{slot_index}"),
                    track_id: String::from(track_name),
                    slot_index,
                    node_name: fx_name.clone(),
                    node_id: fx_nid,
                    dense_id: None,
                    kind,
                });
            }
        }
    }

    if let Some(cfg) = graph.nodes.get(track_name) {
        let canon = resolve_canonical_module(&cfg.module_type);
        if stereo_width_node_id.is_none() && is_stereo_width_canonical(&canon) {
            stereo_width_node_id = Some(root_node_id);
        }
        if compressor_slots.len() < TELEM_MAX_COMP_SLOTS
            && let Some(kind) = classify_dynamics_module(&canon)
        {
            compressor_slots.push(CompressorGrSlot {
                slot_key: String::from(track_name),
                track_id: String::from(track_name),
                slot_index: 0,
                node_name: String::from(track_name),
                node_id: root_node_id,
                dense_id: None,
                kind,
            });
        }
    }

    let ext = tonalang::lens::mix::extract_track_mix_extensions(source, track_name);
    let mut pre_fader_send_mask = 0_u64;
    for bus in &ext.pre_fader_sends {
        if let Some(bit) = send_bus_name_to_bit(bus) {
            pre_fader_send_mask |= 1_u64 << bit;
        }
    }

    TrackMeterSlot {
        name: String::from(track_name),
        meter_node_id,
        meter_dense_id: None,
        root_node_id,
        is_return: input.is_return,
        eq_tap_node_id,
        eq_tap_dense_id: None,
        fx_chain_nodes,
        stereo_width_node_id,
        phase_inverted: ext.phase_inverted,
        pre_fader_send_mask,
    }
}
