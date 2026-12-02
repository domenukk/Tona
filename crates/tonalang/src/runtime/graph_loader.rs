//! Graph compilation loading, quantized hot-reload, and runtime metadata synchronization (`M22.1`).

use alloc::{borrow::Cow, string::String, vec, vec::Vec};

use audio_engine::{
    commands::AudioCommand,
    data_model::{MidiEvent, TimedMidiEvent},
    graph::{NodeDefinition, NodeId},
    metronome::SampleTransportClock,
    offline_renderer::OfflineRenderContext,
    persistence::{SerializedGraph, compile_topology},
};
use hashbrown::{HashMap, HashSet};

use super::{
    AudioRuntime, send_audio_command,
    types::{
        AutomationCurve, expand_note_events, mark_superseded_automations, parse_automation_event,
    },
    wire_crossfade::{self, remap_persisted_node_ids},
};
use crate::{
    audio_engine_bridge::compile_to_serialized_graph,
    types::{
        CompiledGraph, ScheduledEvent,
        constants::{MODULE_SAMPLER, MODULE_WAVETABLE, NODE_MASTER, PARAM_BYPASS},
    },
};

pub fn beat_to_metronome_sample_pos(beat: f64, sample_rate: f32, bpm: f64) -> u64 {
    let clamped = beat.max(0.0);
    let spb = SampleTransportClock::samples_per_quarter_beat(sample_rate, bpm.max(20.0));
    libm::floor(clamped * spb + 0.5) as u64
}

fn sorted_serialized_nodes<'a>(
    serialized: &'a SerializedGraph,
    id_to_name: &HashMap<NodeId, String>,
) -> Vec<(&'a NodeId, &'a audio_engine::persistence::SerializedNode)> {
    let mut ordered_nodes: Vec<_> = serialized.nodes.iter().collect();
    ordered_nodes.sort_by(|(id_a, _), (id_b, _)| {
        match (id_to_name.get(*id_a), id_to_name.get(*id_b)) {
            (Some(name_a), Some(name_b)) => name_a.cmp(name_b),
            (Some(_), None) => core::cmp::Ordering::Less,
            (None, Some(_)) => core::cmp::Ordering::Greater,
            (None, None) => id_a.cmp(id_b),
        }
    });
    ordered_nodes
}

const STANDARD_A4_HZ: f64 = 440.0;
const TUNING_HZ_EPS: f64 = 1.0e-6;
const MIDI_A4_NOTE: u8 = 69;
const PARAM_SCL_DATA: &str = "scl_data";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeTuningOverride<'a> {
    InheritGraphTuning,
    ExplicitSclData(&'a str),
}

#[must_use]
fn node_tuning_override<'a>(
    compiled: &'a CompiledGraph,
    id_to_name: &HashMap<NodeId, String>,
    node_id: NodeId,
) -> NodeTuningOverride<'a> {
    let explicit_scl = id_to_name
        .get(&node_id)
        .and_then(|name| compiled.nodes.get(name.as_str()))
        .and_then(|cfg| cfg.params.get(PARAM_SCL_DATA))
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.trim().is_empty());
    match explicit_scl {
        Some(scl) => NodeTuningOverride::ExplicitSclData(scl),
        None => NodeTuningOverride::InheritGraphTuning,
    }
}

fn resolve_graph_tuning(
    compiled: &CompiledGraph,
) -> Option<(String, String, audio_engine::tuning::Tuning)> {
    let a4_hz = compiled
        .section_time_scales
        .get(crate::evaluator::routing_graph::TUNING_A4_HZ_KEY)
        .copied()
        .unwrap_or_else(|| compiled.tuning_a4_hz());
    let system = compiled
        .section_time_scales
        .get(crate::evaluator::routing_graph::TUNING_SYSTEM_KEY)
        .copied()
        .map_or(
            crate::evaluator::routing_graph::TuningSystem::Edo12,
            crate::evaluator::routing_graph::TuningSystem::from_code,
        );
    let is_custom = system != crate::evaluator::routing_graph::TuningSystem::Edo12
        || (a4_hz - STANDARD_A4_HZ).abs() > TUNING_HZ_EPS;
    if !is_custom {
        return None;
    }
    let (scl, kbm) = crate::evaluator::routing_graph::build_scl_and_kbm(system, a4_hz);
    match audio_engine::tuning::Tuning::from_scl(&scl, Some(&kbm)) {
        Ok(parsed) => Some((scl, kbm, parsed)),
        Err(err) => {
            tracing::warn!(error = %err, "Failed parsing synthesized graph tuning SCL/KBM");
            None
        }
    }
}

fn dispatch_node_graph_tuning(
    sender: &audio_engine::offline_renderer::OfflineCommandSender,
    node_id: NodeId,
    s_node: &audio_engine::persistence::SerializedNode,
    tuning: Option<&(String, String, audio_engine::tuning::Tuning)>,
    override_mode: NodeTuningOverride<'_>,
    force_reset_default: bool,
) {
    if let NodeTuningOverride::ExplicitSclData(scl) = override_mode {
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                audio_engine::graph::GraphMessage::LoadScl {
                    data: scl.as_bytes().to_vec(),
                },
            ),
            "load_graph:LoadExplicitNodeScl"
        );
        return;
    }
    let canonical = crate::audio_engine_bridge::resolve_canonical_module(&s_node.module_type);
    if canonical == crate::types::constants::MODULE_DRUM_MACHINE {
        return;
    }
    if canonical == "Oscillator" {
        if !s_node.parameters.contains_key("freq") && !s_node.parameters.contains_key("frequency") {
            let target_hz = tuning.map_or(STANDARD_A4_HZ as f32, |(_, _, t)| {
                t.note_to_freq(MIDI_A4_NOTE)
            });
            if tuning.is_some() || force_reset_default {
                send_audio_command!(
                    sender,
                    AudioCommand::UpdateParam(node_id, Cow::Borrowed("freq"), target_hz),
                    "load_graph:SetOscillatorTuningFreq"
                );
            }
        }
        return;
    }
    if let Some((scl, kbm, _)) = tuning {
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                audio_engine::graph::GraphMessage::LoadScl {
                    data: scl.as_bytes().to_vec(),
                },
            ),
            "load_graph:LoadScl"
        );
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                audio_engine::graph::GraphMessage::LoadKbm {
                    data: kbm.as_bytes().to_vec(),
                },
            ),
            "load_graph:LoadKbm"
        );
    } else if force_reset_default {
        let (scl, kbm) = crate::evaluator::routing_graph::build_scl_and_kbm(
            crate::evaluator::routing_graph::TuningSystem::Edo12,
            STANDARD_A4_HZ,
        );
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                audio_engine::graph::GraphMessage::LoadScl {
                    data: scl.as_bytes().to_vec(),
                },
            ),
            "hot_reload:ResetDefaultScl"
        );
        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(
                node_id,
                audio_engine::graph::GraphMessage::LoadKbm {
                    data: kbm.as_bytes().to_vec(),
                },
            ),
            "hot_reload:ResetDefaultKbm"
        );
    }
}

fn is_sample_backed_module(module_type: &str) -> bool {
    module_type == MODULE_SAMPLER
        || module_type == MODULE_WAVETABLE
        || module_type == crate::types::constants::MODULE_GRANULAR
        || module_type == crate::types::constants::MODULE_AUDIO_CLIP
}

fn dispatch_topology_update(
    context: &OfflineRenderContext,
    node_ids: &[NodeId],
    wires: &[audio_engine::persistence::SerializedWire],
    mut definitions: HashMap<NodeId, NodeDefinition>,
    label: &'static str,
) {
    let mut def_slice: Vec<(NodeId, NodeDefinition)> = Vec::with_capacity(node_ids.len());
    for id in node_ids {
        if let Some(def) = definitions.remove(id) {
            def_slice.push((*id, def));
        }
    }
    match compile_topology(node_ids, wires, &def_slice) {
        Ok((compiled_wires, exec_order)) => {
            send_audio_command!(
                context.command_sender(),
                AudioCommand::UpdateTopology {
                    wires: compiled_wires,
                    execution_order: exec_order,
                    definitions: def_slice,
                    modulations: Vec::new(),
                },
                label
            );
        }
        Err(e) => {
            #[cfg(feature = "std")]
            std::eprintln!("[AudioRuntime::{label}] ERROR compiling topology: {e}");
            #[cfg(not(feature = "std"))]
            {
                tracing::error!("[AudioRuntime::{label}] ERROR compiling topology: {e}");
                super::AUDIO_CMD_ERROR_COUNT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            }
        }
    }
}

fn select_master_output_node(
    context: &OfflineRenderContext,
    name_to_id: &HashMap<String, NodeId>,
    node_ids: &[NodeId],
) {
    if let Some(&master_id) = name_to_id.get(NODE_MASTER) {
        send_audio_command!(
            context.command_sender(),
            AudioCommand::SetMasterOutput(Some(master_id)),
            "SetMasterOutput"
        );
    } else if let Some(&first_id) = node_ids.first() {
        send_audio_command!(
            context.command_sender(),
            AudioCommand::SetMasterOutput(Some(first_id)),
            "SetMasterOutputFallback"
        );
    }
}

fn gate_sequenced_noise_nodes(
    compiled: &CompiledGraph,
    name_to_id: &HashMap<String, NodeId>,
    context: &OfflineRenderContext,
) {
    for (node_name, node_cfg) in &compiled.nodes {
        if node_cfg.module_type.eq_ignore_ascii_case("Noise")
            && compiled.events.iter().any(|ev| {
                ev.target_id == *node_name
                    && (ev.event_type == crate::types::constants::EVENT_NOTE_ON
                        || ev.event_type == "play_chord"
                        || ev.event_type == "chords")
            })
            && let Some(&node_id) = name_to_id.get(node_name)
        {
            let off_ev = TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 0,
                    velocity: 0.0,
                },
            };
            send_audio_command!(
                context.command_sender(),
                AudioCommand::InjectMidi(node_id, vec![off_ev]),
                "load_graph:GateSequencedNoise"
            );
        }
    }
}

impl AudioRuntime {
    pub(super) fn sync_metronome_and_graph_caches(
        &mut self,
        compiled: &CompiledGraph,
        seek_clock: bool,
    ) {
        let (num, den) = compiled.meter();
        self.metronome.set_sample_rate(self.sample_rate);
        self.metronome
            .set_bpm(self.bpm.max(20.0) * self.audio_pll.rate_ratio());
        self.metronome.set_meter(num, den);

        for master_key in [NODE_MASTER, "master"] {
            if let Some(master_cfg) = compiled.nodes.get(master_key) {
                if let Some(enabled_val) = master_cfg.params.get("metronome_enabled") {
                    let is_on = enabled_val
                        .as_bool()
                        .or_else(|| enabled_val.as_f64().map(|n| n >= 0.5))
                        .is_some_and(|flag| flag);
                    self.metronome.set_enabled(is_on);
                }
                if let Some(vol_db) = master_cfg
                    .params
                    .get("metronome_volume_db")
                    .and_then(serde_json::Value::as_f64)
                {
                    self.metronome.set_gain_db(vol_db as f32);
                }
            }
        }

        if seek_clock {
            self.metronome_sample_pos = beat_to_metronome_sample_pos(
                self.current_beat,
                self.sample_rate,
                self.metronome.bpm(),
            );
            self.metronome.seek_sample(self.metronome_sample_pos);
        }

        self.macro_bindings = compiled.macro_bindings();
        self.active_span_index = compiled.build_active_source_span_index();
    }

    fn spawn_and_configure_cold_nodes(
        &mut self,
        compiled: &CompiledGraph,
        serialized: &SerializedGraph,
        id_to_name: &HashMap<NodeId, String>,
        context: &OfflineRenderContext,
    ) -> (Vec<NodeId>, HashMap<NodeId, NodeDefinition>) {
        let mut definitions = HashMap::new();
        let mut node_ids = Vec::with_capacity(serialized.nodes.len());
        let graph_tuning = resolve_graph_tuning(compiled);
        for (node_id, s_node) in sorted_serialized_nodes(serialized, id_to_name) {
            let node_cfg = id_to_name
                .get(node_id)
                .and_then(|n| compiled.nodes.get(n.as_str()));
            let plugin_path = node_cfg
                .and_then(|cfg| cfg.params.get(crate::types::constants::PARAM_PLUGIN_PATH))
                .and_then(serde_json::Value::as_str);
            let resolved_patch = node_cfg
                .and_then(|cfg| {
                    cfg.params
                        .get(tona_studio_protocol::tonarack_patch::PARAM_PATCH)
                })
                .and_then(serde_json::Value::as_str)
                .and_then(|raw| self.resolve_patch_arg(raw));
            let node = crate::audio_engine_bridge::create_plugin_audio_module_with_patch(
                &s_node.module_type,
                plugin_path,
                resolved_patch.as_deref(),
            );
            definitions.insert(*node_id, node.definition());
            node_ids.push(*node_id);
            self.seed_node_parameter_baselines(*node_id, &s_node.module_type, node.as_ref());
            send_audio_command!(
                context.command_sender(),
                AudioCommand::SpawnNode(*node_id, node),
                "load_graph:SpawnNode"
            );
            if let Some(cfg) = id_to_name
                .get(node_id)
                .and_then(|n| compiled.nodes.get(n.as_str()))
            {
                self.forward_node_string_parameters(&context.command_sender(), *node_id, cfg);
            }
            self.apply_serialized_node_params(*node_id, s_node, &context.command_sender(), false);
            dispatch_node_graph_tuning(
                &context.command_sender(),
                *node_id,
                s_node,
                graph_tuning.as_ref(),
                node_tuning_override(compiled, id_to_name, *node_id),
                false,
            );
            if is_sample_backed_module(&s_node.module_type) {
                let config = id_to_name
                    .get(node_id)
                    .and_then(|name| compiled.nodes.get(name.as_str()));
                let sender = context.command_sender();
                self.load_sampler_or_wavetable_node(*node_id, &s_node.module_type, config, &sender);
            }
        }
        self.active_tuning = graph_tuning.map(|(_, _, t)| t);
        (node_ids, definitions)
    }

    fn apply_serialized_node_params(
        &mut self,
        node_id: NodeId,
        s_node: &audio_engine::persistence::SerializedNode,
        sender: &audio_engine::offline_renderer::OfflineCommandSender,
        is_persisted: bool,
    ) {
        if is_persisted && !s_node.parameters.contains_key(PARAM_BYPASS) {
            send_audio_command!(
                sender,
                AudioCommand::SetNodeBypass(node_id, false),
                "hot_reload:ClearNodeBypass"
            );
        }
        let mut ordered_params: Vec<_> = s_node.parameters.iter().collect();
        ordered_params
            .sort_by_key(|(name, _)| (!matches!(name.as_str(), "preset" | "style"), *name));
        for (param_name, param_val) in ordered_params {
            if param_name
                == crate::audio_engine_bridge::modulation_mapping::PARAM_INTERNAL_CABLE_OFFSET
            {
                continue;
            }
            if param_name == PARAM_BYPASS {
                send_audio_command!(
                    sender,
                    AudioCommand::SetNodeBypass(node_id, *param_val >= 0.5),
                    "SetNodeBypass"
                );
            }
            let resolved_name =
                crate::audio_engine_bridge::resolve_parameter_name(&s_node.module_type, param_name);
            let normalized_val = crate::audio_engine_bridge::normalize_parameter_value(
                &s_node.module_type,
                &resolved_name,
                f64::from(*param_val),
            ) as f32;
            let param_changed = !is_persisted
                || self
                    .locked_param_baselines
                    .get(&(node_id, resolved_name.clone()))
                    .is_none_or(|prev| (*prev - normalized_val).abs() > 1e-6);
            self.locked_param_baselines
                .insert((node_id, resolved_name.clone()), normalized_val);
            if crate::audio_engine_bridge::resolve_canonical_module(&s_node.module_type)
                == crate::types::constants::MODULE_SAMPLER
                && matches!(
                    param_name.as_str(),
                    "pitch" | "pitch_shift" | "transpose" | "pitch_semitones" | "pitch_offset"
                )
            {
                self.locked_param_baselines.insert(
                    (
                        node_id,
                        super::events::PORT_SAMPLER_PITCH_OFFSET.to_string(),
                    ),
                    normalized_val,
                );
            }
            if param_changed {
                send_audio_command!(
                    sender,
                    AudioCommand::UpdateParam(node_id, Cow::Owned(resolved_name), normalized_val,),
                    "UpdateParam"
                );
            }
        }
    }

    fn rebuild_mod_map_targets(&mut self, serialized: &SerializedGraph) {
        self.mod_map_targets.clear();
        self.mod_map_sync.clear();
        for wire in &serialized.wires {
            let Some(mm_node) = serialized.nodes.get(&wire.source_node).filter(|n| {
                n.module_type == audio_engine::modules::names::MODULE_MOD_MAP
                    || n.module_type == "ModMap"
            }) else {
                continue;
            };
            let Some(target_node) = serialized.nodes.get(&wire.target_node) else {
                continue;
            };
            if crate::audio_engine_bridge::modulation_mapping::is_relative_attenuverter_mod_map(
                mm_node,
                &target_node.module_type,
                &wire.target_port,
            ) {
                continue;
            }
            let offset = crate::audio_engine_bridge::modulation_mapping::mod_map_cable_offset(
                mm_node,
                &target_node.module_type,
                &wire.target_port,
                &target_node.parameters,
            );
            let (lower, upper) =
                crate::audio_engine_bridge::modulation_mapping::mod_map_bounds(mm_node);
            self.mod_map_sync.insert(
                wire.source_node,
                super::ModMapCenterSync {
                    offset,
                    lower,
                    upper,
                },
            );
            self.mod_map_targets
                .entry((wire.target_node, wire.target_port.to_ascii_lowercase()))
                .or_default()
                .push(wire.source_node);
        }
    }

    pub fn load_graph(&mut self, mut compiled: CompiledGraph, smooth: bool) {
        if smooth && self.current_graph.is_some() {
            let quantize_bars = if self.is_running && self.current_beat > 1e-4 {
                1.0
            } else {
                0.0
            };
            self.hot_reload_quantized(compiled, quantize_bars);
            return;
        }
        let inverted_mix_nodes =
            super::mixer_ext::prepare_compiled_graph_mix_extensions(&mut compiled);

        self.bpm = compiled.bpm;
        self.beats_per_bar = compiled.beats_per_bar().max(0.25);
        self.current_beat = compiled.entry_beat.max(0.0);
        self.render_cost_warm = false;
        self.next_event_idx = 0;
        self.pending_quantized_events = None;
        self.mpe_allocator.reset();
        self.active_glides.clear();
        self.voice_syllable_cursors.clear();
        self.voice_phrase_active_until_beat.clear();
        self.locked_param_baselines.clear();
        self.active_step_locks.clear();
        self.step_lock_ports.clear();
        self.reported_step_lock_issues.clear();
        self.sampler_clip_meta.clear();
        self.sampler_clip_zone_slots.clear();

        for (name, buf) in &compiled.sample_buffers {
            self.sample_bank.insert(name.to_lowercase(), buf.clone());
        }
        self.pre_resolve_graph_samples(&compiled);

        let (serialized, name_to_id) = compile_to_serialized_graph(&compiled);
        self.rebuild_mod_map_targets(&serialized);
        self.name_to_node_id.clone_from(&name_to_id);
        self.graph_epoch = self.graph_epoch.wrapping_add(1);
        self.automation_dispatch_cache.clear();

        let prev_subsystem_mask = self.context.state.subsystem_mask;
        let mut context = OfflineRenderContext::new(self.sample_rate as f64, 2);
        context.state.subsystem_mask = prev_subsystem_mask;
        context.state.transport.bpm = self.bpm as f32;

        let id_to_name: HashMap<NodeId, String> = name_to_id
            .iter()
            .map(|(name, id)| (*id, name.clone()))
            .collect();
        let (node_ids, definitions) =
            self.spawn_and_configure_cold_nodes(&compiled, &serialized, &id_to_name, &context);

        dispatch_topology_update(
            &context,
            &node_ids,
            &serialized.wires,
            definitions,
            "load_graph",
        );
        select_master_output_node(&context, &name_to_id, &node_ids);

        let mut sorted = expand_note_events(&compiled.events);
        self.automations = compiled
            .events
            .iter()
            .filter_map(parse_automation_event)
            .collect();
        mark_superseded_automations(&mut self.automations);
        sorted.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
        gate_sequenced_noise_nodes(&compiled, &name_to_id, &context);

        let cmd_sender = context.command_sender();
        self.preload_multi_clip_sampler_zones(&compiled, &name_to_id, &cmd_sender);
        let cmd_rx = cmd_sender.receiver();
        let prev_rt = context.state.realtime_safety_checks;
        context.state.realtime_safety_checks = false;
        Self::sync_mixer_track_output_nodes(
            &compiled,
            &name_to_id,
            &mut context.state,
            &mut self.mixer_track_outputs,
            &mut self.retained_mixer_buffers,
        );
        context.state.process_incoming_commands(&cmd_rx);
        super::mixer_ext::install_prepared_mix_ext_nodes(
            &mut context.state,
            &name_to_id,
            &inverted_mix_nodes,
        );
        #[cfg(feature = "super-nodes")]
        let activate_sr = f64::from(self.sample_rate.max(8_000.0));
        for node in context.state.nodes.iter_mut().flatten() {
            let was_bypassed = node.is_bypassed();
            #[cfg(feature = "super-nodes")]
            if node
                .as_any()
                .is::<audio_engine::modules::sampler::SamplerNode>()
            {
                node.activate(activate_sr, 1024);
            }
            node.reset();
            if was_bypassed {
                node.set_bypass(true);
            }
        }
        Self::configure_drum_rack_nodes(&self.sample_bank, &mut context, &compiled, &name_to_id);
        context.state.realtime_safety_checks = prev_rt;

        self.current_serialized_wires.clone_from(&serialized.wires);
        self.next_event_idx =
            sorted.partition_point(|ev| ev.time_in_beats < self.current_beat - 1e-6);
        self.sorted_events = sorted;
        self.sync_metronome_and_graph_caches(&compiled, true);
        self.context = context;
        let nodes_snapshot = compiled.nodes.clone();
        let events_snapshot = self.sorted_events.clone();
        self.current_graph = Some(compiled);
        self.rebuild_downstream_pitch_lock_cache();
        self.rebuild_precomputed_voice_phrases(&nodes_snapshot, &events_snapshot, true, true);
        self.sync_engine_transport();
    }

    fn capture_hot_reload_fadeout_if_needed(&mut self, wires_modified: bool) {
        if wires_modified && self.is_running {
            let xfade_frames =
                wire_crossfade::WireCrossfadeRamp::frames_for_sample_rate(self.sample_rate as f64);
            let mut fadeout_buf = vec![0.0f32; xfade_frames * 2];
            let cmd_sender = self.context.command_sender();
            let cmd_rx = cmd_sender.receiver();
            self.context.state.process(&mut fadeout_buf, None, &cmd_rx);
            let mut fadeout_l = Vec::with_capacity(xfade_frames);
            let mut fadeout_r = Vec::with_capacity(xfade_frames);
            for i in 0..xfade_frames {
                fadeout_l.push(fadeout_buf[i * 2]);
                fadeout_r.push(fadeout_buf[i * 2 + 1]);
            }
            self.wire_crossfade =
                Some(wire_crossfade::WireCrossfadeRamp::new(fadeout_l, fadeout_r));
        }
    }

    fn sync_hot_reload_nodes(
        &mut self,
        compiled: &CompiledGraph,
        serialized: &SerializedGraph,
        id_to_name: &HashMap<NodeId, String>,
        prev_persisted_ids: &HashSet<NodeId>,
        topology_changed: bool,
    ) -> (Vec<NodeId>, HashMap<NodeId, NodeDefinition>) {
        let mut definitions = HashMap::new();
        let mut node_ids = Vec::with_capacity(serialized.nodes.len());
        let sender = self.context.command_sender();
        let had_prev_tuning = self.active_tuning.is_some();
        let graph_tuning = resolve_graph_tuning(compiled);

        for (node_id, s_node) in sorted_serialized_nodes(serialized, id_to_name) {
            let node_cfg = id_to_name.get(node_id).and_then(|n| compiled.nodes.get(n));
            let plugin_path = node_cfg
                .and_then(|cfg| cfg.params.get(crate::types::constants::PARAM_PLUGIN_PATH))
                .and_then(serde_json::Value::as_str);
            let resolved_patch = node_cfg
                .and_then(|cfg| {
                    cfg.params
                        .get(tona_studio_protocol::tonarack_patch::PARAM_PATCH)
                })
                .and_then(serde_json::Value::as_str)
                .and_then(|raw| self.resolve_patch_arg(raw));
            if topology_changed {
                definitions.insert(
                    *node_id,
                    crate::audio_engine_bridge::cached_module_definition(&s_node.module_type),
                );
            }
            node_ids.push(*node_id);

            let is_persisted = prev_persisted_ids.contains(node_id);
            if !is_persisted {
                let node = crate::audio_engine_bridge::create_plugin_audio_module_with_patch(
                    &s_node.module_type,
                    plugin_path,
                    resolved_patch.as_deref(),
                );
                self.seed_node_parameter_baselines(*node_id, &s_node.module_type, node.as_ref());
                send_audio_command!(
                    sender,
                    AudioCommand::SpawnNode(*node_id, node),
                    "hot_reload:SpawnNode"
                );
            }
            if let Some(cfg) = id_to_name
                .get(node_id)
                .and_then(|n| compiled.nodes.get(n.as_str()))
            {
                self.forward_node_string_parameters(&sender, *node_id, cfg);
            }
            self.apply_serialized_node_params(*node_id, s_node, &sender, is_persisted);
            dispatch_node_graph_tuning(
                &sender,
                *node_id,
                s_node,
                graph_tuning.as_ref(),
                node_tuning_override(compiled, id_to_name, *node_id),
                had_prev_tuning && is_persisted,
            );

            if is_sample_backed_module(&s_node.module_type) {
                let config = id_to_name
                    .get(node_id)
                    .and_then(|name| compiled.nodes.get(name.as_str()));
                let sampler_cfg_changed = !is_persisted
                    || self
                        .current_graph
                        .as_ref()
                        .and_then(|g| {
                            id_to_name
                                .get(node_id)
                                .and_then(|name| g.nodes.get(name.as_str()))
                        })
                        .is_none_or(|old_cfg| Some(old_cfg) != config);
                if sampler_cfg_changed {
                    self.voice_syllable_cursors.insert(*node_id, 0);
                    self.voice_phrase_active_until_beat.remove(node_id);
                    if let Some(st) = self.voice_node_runtime_state.get_mut(node_id) {
                        st.last_loaded_sample_key = None;
                        st.window_start_beat = -1.0;
                        st.pending_seek_phrase_anchor = None;
                    }
                    self.load_sampler_or_wavetable_node(
                        *node_id,
                        &s_node.module_type,
                        config,
                        &sender,
                    );
                    if config.is_some_and(|cfg| {
                        cfg.params
                            .get("voice_phrase_legato")
                            .and_then(serde_json::Value::as_bool)
                            .is_some_and(|f| f)
                    }) {
                        send_audio_command!(
                            sender,
                            AudioCommand::SendNodeMessage(
                                *node_id,
                                audio_engine::graph::GraphMessage::ClearSlices,
                            ),
                            "hot_reload:ClearSlicesPhraseLegato"
                        );
                    }
                }
            }
        }
        self.active_tuning = graph_tuning.map(|(_, _, t)| t);
        (node_ids, definitions)
    }

    fn despawn_removed_nodes(&mut self, prev_persisted_ids: &HashSet<NodeId>, node_ids: &[NodeId]) {
        for &old_id in prev_persisted_ids {
            if !node_ids.contains(&old_id) {
                send_audio_command!(
                    self.context.command_sender(),
                    AudioCommand::DespawnNode(old_id),
                    "hot_reload:DespawnNode"
                );
                self.locked_param_baselines
                    .retain(|(id, _), _| *id != old_id);
                self.active_step_locks.retain(|(id, _)| *id != old_id);
                self.step_lock_ports.retain(|(id, _), _| *id != old_id);
                self.reported_step_lock_issues
                    .retain(|(id, _, _)| *id != old_id);
                self.sampler_clip_meta.remove(old_id);
                self.voice_node_runtime_state.remove(&old_id);
                self.voice_syllable_cursors.remove(&old_id);
                self.voice_phrase_active_until_beat.remove(&old_id);
            }
        }
    }

    fn commit_hot_reload_events(
        &mut self,
        next_swap_beat: f64,
        mut expanded: Vec<ScheduledEvent>,
        new_automations: Vec<AutomationCurve>,
    ) {
        if next_swap_beat > self.current_beat + 1e-4 {
            self.sorted_events
                .retain(|ev| ev.time_in_beats < next_swap_beat - 1e-4 || ev.is_release());
            self.next_event_idx = self.next_event_idx.min(self.sorted_events.len());
            self.pending_quantized_events = Some((next_swap_beat, expanded, new_automations));
        } else {
            self.pending_quantized_events = None;
            self.automations = new_automations;
            for ev in self.sorted_events.iter().skip(self.next_event_idx) {
                if ev.is_release() && !Self::contains_matching_event(&expanded, ev) {
                    expanded.push(ev.clone());
                }
            }
            expanded.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
            self.next_event_idx =
                expanded.partition_point(|ev| ev.time_in_beats < self.current_beat - 1e-6);
            self.sorted_events = expanded;
        }
    }

    /// Hot-reloads a new compiled graph seamlessly at the next quantized bar boundary.
    pub fn hot_reload_quantized(&mut self, mut compiled: CompiledGraph, quantize_bars: f64) {
        let inverted_mix_nodes =
            super::mixer_ext::prepare_compiled_graph_mix_extensions(&mut compiled);
        self.beats_per_bar = compiled.beats_per_bar().max(0.25);
        let next_swap_beat =
            if quantize_bars <= 0.0 || !self.is_running || self.current_beat <= 1e-4 {
                self.current_beat
            } else {
                let bar_beats = (quantize_bars * self.beats_per_bar).max(0.25);
                let rem = self.current_beat.rem_euclid(bar_beats);
                if rem <= 1e-4 {
                    self.current_beat
                } else {
                    (self.current_beat / bar_beats).ceil() * bar_beats
                }
            };

        self.bpm = compiled.bpm;
        self.sync_engine_transport();

        for (name, buf) in &compiled.sample_buffers {
            self.sample_bank.insert(name.to_lowercase(), buf.clone());
        }
        self.pre_resolve_graph_samples(&compiled);

        let (serialized, name_to_id) = compile_to_serialized_graph(&compiled);
        let prev_persisted_ids: HashSet<NodeId> = self
            .name_to_node_id
            .values()
            .copied()
            .chain(
                self.current_serialized_wires
                    .iter()
                    .flat_map(|w| [w.source_node, w.target_node]),
            )
            .collect();

        let (serialized, name_to_id) = remap_persisted_node_ids(
            serialized,
            name_to_id,
            &self.name_to_node_id,
            self.current_graph.as_ref(),
            &self.current_serialized_wires,
        );
        self.rebuild_mod_map_targets(&serialized);

        let wires_modified = wire_crossfade::detect_reconnected_wires(
            &self.current_serialized_wires,
            &serialized.wires,
        );
        let topology_changed = wires_modified
            || serialized.nodes.len() != prev_persisted_ids.len()
            || serialized
                .nodes
                .keys()
                .any(|id| !prev_persisted_ids.contains(id));
        self.capture_hot_reload_fadeout_if_needed(topology_changed);
        self.current_serialized_wires.clone_from(&serialized.wires);

        let id_to_name: HashMap<NodeId, String> = name_to_id
            .iter()
            .map(|(name, id)| (*id, name.clone()))
            .collect();

        let (node_ids, definitions) = self.sync_hot_reload_nodes(
            &compiled,
            &serialized,
            &id_to_name,
            &prev_persisted_ids,
            topology_changed,
        );

        if topology_changed {
            dispatch_topology_update(
                &self.context,
                &node_ids,
                &serialized.wires,
                definitions,
                "hot_reload",
            );
        }

        self.despawn_removed_nodes(&prev_persisted_ids, &node_ids);
        self.name_to_node_id = name_to_id;
        self.graph_epoch = self.graph_epoch.wrapping_add(1);
        self.automation_dispatch_cache.clear();

        if topology_changed {
            select_master_output_node(&self.context, &self.name_to_node_id, &node_ids);
        }

        let mut new_automations: Vec<AutomationCurve> = compiled
            .events
            .iter()
            .filter_map(parse_automation_event)
            .collect();
        mark_superseded_automations(&mut new_automations);
        let mut expanded = expand_note_events(&compiled.events);
        expanded.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));

        let cmd_sender = self.context.command_sender();
        let name_map_snapshot = self.name_to_node_id.clone();
        self.preload_multi_clip_sampler_zones(&compiled, &name_map_snapshot, &cmd_sender);
        let cmd_rx = cmd_sender.receiver();
        let prev_rt = self.context.state.realtime_safety_checks;
        self.context.state.realtime_safety_checks = false;
        Self::sync_mixer_track_output_nodes(
            &compiled,
            &self.name_to_node_id,
            &mut self.context.state,
            &mut self.mixer_track_outputs,
            &mut self.retained_mixer_buffers,
        );
        self.context.state.process_incoming_commands(&cmd_rx);
        #[cfg(feature = "super-nodes")]
        {
            let activate_sr = f64::from(self.sample_rate.max(8_000.0));
            for node in self.context.state.nodes.iter_mut().flatten() {
                if let Some(sampler) = node
                    .as_any_mut()
                    .downcast_mut::<audio_engine::modules::sampler::SamplerNode>()
                    && !sampler.scratch.node_activated
                {
                    sampler.activate_impl(activate_sr, 1024);
                }
            }
        }
        super::mixer_ext::install_prepared_mix_ext_nodes(
            &mut self.context.state,
            &self.name_to_node_id,
            &inverted_mix_nodes,
        );
        Self::configure_drum_rack_nodes(
            &self.sample_bank,
            &mut self.context,
            &compiled,
            &self.name_to_node_id,
        );
        self.context.state.realtime_safety_checks = prev_rt;

        let immediate_swap = next_swap_beat <= self.current_beat + 1e-4;
        self.commit_hot_reload_events(next_swap_beat, expanded, new_automations);
        self.sync_metronome_and_graph_caches(&compiled, false);
        let nodes_snapshot = compiled.nodes.clone();
        let mut combined_voice_events = self.sorted_events.clone();
        if let Some((_, ref pending_evs, _)) = self.pending_quantized_events {
            combined_voice_events.extend_from_slice(pending_evs);
        }
        self.current_graph = Some(compiled);
        self.rebuild_downstream_pitch_lock_cache();
        self.rebuild_precomputed_voice_phrases(
            &nodes_snapshot,
            &combined_voice_events,
            false,
            immediate_swap,
        );
    }
}
