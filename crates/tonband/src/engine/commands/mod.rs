use alloc::borrow::Cow;

use super::{
    AudioCommand, AudioThreadState, CommandReceiver, DataValue, GraphMessage, NodeId, UndoAction,
};

mod automation_recording;
mod cold_handlers;
mod ipc;
#[cfg(test)]
mod tests;

use cold_handlers::LoadSampleCmd;

/// Maximum number of commands processed per audio block when real-time safety checks are enabled.
pub const MAX_COMMANDS_PER_BLOCK: usize = 256;
/// Bitmask mapping macro knob index `0..16` into `modulation_macros`.
const MACRO_KNOB_INDEX_MASK: usize = 0x0F;
/// Normalized macro knob minimum and maximum bounds.
const MACRO_KNOB_MIN: f32 = 0.0;
const MACRO_KNOB_MAX: f32 = 1.0;
/// Canonical bypass parameter name and activation threshold.
const PARAM_BYPASS_NAME: &str = "bypass";
const BYPASS_ACTIVE_THRESHOLD: f32 = 0.5;

pub(crate) fn push_deferred_drop_item(
    deferred_prod: &mut crate::deferred_drop::DeferredDropProducer,
    deferred_cons: Option<&mut crate::deferred_drop::DeferredDropConsumer>,
    item: crate::deferred_drop::DeferredDropItem,
) {
    #[cfg(any(feature = "std", test))]
    let in_rt = crate::safety::is_in_real_time_context();
    #[cfg(not(any(feature = "std", test)))]
    let in_rt = true;

    if let Some(cons) = deferred_cons {
        if !in_rt {
            cons.drain();
            core::mem::drop(item);
            return;
        }
        if deferred_prod.available_slots() == 0 {
            #[cfg(any(feature = "std", test))]
            let _drop_scope = crate::safety::EmergencyOverflowDropScope::enter();
            cons.pop_and_drop_one();
        }
        if let Err(rejected) = deferred_prod.push(item) {
            #[cfg(any(feature = "std", test))]
            let _drop_scope = crate::safety::EmergencyOverflowDropScope::enter();
            core::mem::drop(rejected);
        }
        return;
    }

    if let Err(rejected) = deferred_prod.push(item) {
        #[cfg(any(feature = "std", test))]
        let _drop_scope = crate::safety::EmergencyOverflowDropScope::enter();
        crate::logging::warn!(
            "DeferredDropRing full ({} overflows) while retiring heap allocation; dropping fallback in place",
            deferred_prod.overflow_count()
        );
        core::mem::drop(rejected);
    }
}

pub(crate) fn push_to_gc_queue<T: crate::deferred_drop::IntoDeferredDrop>(
    queue: Option<&alloc::sync::Arc<crossbeam_queue::ArrayQueue<T>>>,
    deferred_prod: &mut crate::deferred_drop::DeferredDropProducer,
    deferred_cons: Option<&mut crate::deferred_drop::DeferredDropConsumer>,
    item: T,
) {
    if let Some(gc_q) = queue {
        if let Some(evicted) = gc_q.force_push(item) {
            crate::logging::warn!("GC ArrayQueue full, routing evicted item to DeferredDropRing");
            if let Some(def_item) = evicted.into_deferred_drop() {
                push_deferred_drop_item(deferred_prod, deferred_cons, def_item);
            }
        }
    } else if let Some(def_item) = item.into_deferred_drop() {
        push_deferred_drop_item(deferred_prod, deferred_cons, def_item);
    }
}

impl AudioThreadState {
    pub fn process_incoming_commands(&mut self, rx: &(impl CommandReceiver + ?Sized)) -> bool {
        let mut rebuild = false;
        let mut count = 0;
        while (count < MAX_COMMANDS_PER_BLOCK || !self.realtime_safety_checks)
            && let Some(cmd) = rx.try_receive()
        {
            rebuild |= self.handle_command(cmd);
            count += 1;
        }
        if rebuild {
            self.pending_rebuild = true;
            self.recompute_active_nodes_preserving_master_fx_bypass();
        }
        rebuild
    }

    pub fn handle_command(&mut self, cmd: AudioCommand) -> bool {
        let mut rebuild = false;
        match cmd {
            AudioCommand::SpawnNode(id, node) => {
                self.handle_spawn_node(id, node);
                self.init_node_bypass_slot(id);
                rebuild = true;
            }
            AudioCommand::DespawnNode(id) => {
                self.clear_node_bypass_slot(id);
                self.handle_despawn_node(id);
                rebuild = true;
            }
            AudioCommand::UpdateTopology {
                wires,
                execution_order,
                definitions,
                modulations,
            } => {
                self.handle_update_topology(wires, execution_order, definitions, modulations);
                rebuild = true;
            }
            AudioCommand::InjectMidi(id, events) => {
                self.command_scratch.push((id, events));
            }
            AudioCommand::InjectMidiEvent(id, event) => {
                self.inject_midi_event_in_place(id, event);
            }
            AudioCommand::InjectMidiInline(id, events) => {
                for event in events {
                    self.inject_midi_event_in_place(id, event);
                }
            }
            AudioCommand::AddMidiMapping { binding, mapping } => {
                self.handle_add_midi_mapping(binding, mapping);
            }
            AudioCommand::RemoveMidiMapping { binding } => {
                self.handle_remove_midi_mapping(binding);
            }
            AudioCommand::ClearAllMidiMappings => {
                self.midi_mappings.clear();
            }
            AudioCommand::UpdateParam(id, name, val) => {
                self.handle_update_param(id, name, val);
            }
            AudioCommand::UpdateParamStatic(id, name, val) => {
                self.handle_update_param(id, Cow::Borrowed(name), val);
            }
            AudioCommand::SetSliceRegions(id, slices) => {
                self.handle_set_slice_regions_boxed(id, slices);
            }
            AudioCommand::SetSliceRegionsInline {
                node_id,
                offset,
                total_len,
                regions,
            } => {
                #[cfg(feature = "super-nodes")]
                self.handle_set_slice_regions_inline(
                    node_id,
                    usize::from(offset),
                    usize::from(total_len),
                    regions.as_slice(),
                );
                #[cfg(not(feature = "super-nodes"))]
                crate::logging::warn!(
                    "SetSliceRegionsInline: super-nodes feature disabled for {node_id:?} (offset={offset}, total={total_len}, len={})",
                    regions.as_slice().len()
                );
            }
            AudioCommand::UpdateNodeParameter(id, name, val) => {
                self.handle_update_node_parameter(id, name, val);
            }
            AudioCommand::UpdateParamIndexed(id, idx, val) => {
                self.handle_update_param_indexed(id, idx, val);
            }
            AudioCommand::SetGain(id, val) => {
                self.handle_set_gain(id, val);
            }
            AudioCommand::SetStringParameter(id, name, val) => {
                self.handle_set_string_parameter(id, &name, &val);
            }
            AudioCommand::SetMasterOutput(id) => {
                self.handle_set_master_output(id);
                rebuild = true;
            }
            AudioCommand::LoadSample {
                node_id,
                note,
                data,
                sample_rate,
                channels,
                base_bpm,
                layer,
            } => {
                self.handle_load_sample_cmd(LoadSampleCmd {
                    node_id,
                    note,
                    data,
                    sample_rate,
                    channels,
                    base_bpm,
                    layer,
                });
            }
            AudioCommand::LoadPlugin(id, path) => {
                self.handle_load_plugin(id, path);
            }
            AudioCommand::LoadPluginBlob(id, data) => {
                self.handle_load_plugin_blob(id, data);
            }
            AudioCommand::SendNodeMessage(id, msg) => {
                self.handle_send_node_message(id, msg);
            }
            AudioCommand::ForceRebuild => {
                rebuild = true;
            }
            AudioCommand::SetParameterOverride {
                node_id,
                param_name,
                active,
            } => {
                self.handle_set_parameter_override(node_id, param_name, active);
            }
            AudioCommand::AddTrackingTap {
                node_id,
                port_name,
                producer,
                target_rate,
            } => {
                self.handle_add_tracking_tap(node_id, port_name, producer, target_rate);
            }
            AudioCommand::RemoveTrackingTap { node_id, port_name } => {
                self.handle_remove_tracking_tap(node_id, &port_name);
            }
            AudioCommand::UpdateTrackRouting(data) => {
                let mut boxed = data;
                let sends = boxed.sends.take();
                let routing = crate::commands::TrackRoutingData {
                    track_id: boxed.track_id,
                    input: boxed.input.clone(),
                    output_node: boxed.output_node,
                    output_routing: boxed.output_routing.clone(),
                    first_fx_node: boxed.first_fx_node,
                    sends,
                };
                self.retire_deferred_drop(boxed);
                self.handle_update_track_routing(routing);
                rebuild = true;
            }
            AudioCommand::UpdateVcaGroup {
                vca_group_id,
                volume,
                mute,
            } => {
                self.handle_update_vca_group(vca_group_id, volume, mute);
            }
            AudioCommand::SetMaxGlobalVoices(max) => {
                self.max_global_voices = max;
            }
            AudioCommand::SetRealtimeSafetyChecks(enabled) => {
                self.realtime_safety_checks = enabled;
            }
            AudioCommand::SetSubsystemMask(mask) => {
                self.subsystem_mask = mask;
                self.compute_active_nodes_for_subsystems();
            }
            AudioCommand::SetNodeBypass(id, bypassed) => {
                self.handle_send_node_message(id, GraphMessage::SetBypass(bypassed));
            }
            AudioCommand::ApplyCompiledPlan(plan) => {
                self.apply_compiled_plan(plan);
            }
            AudioCommand::SetModulationRoute(route) => {
                self.modulation_matrix.set_route(route);
            }
            AudioCommand::RemoveModulationRoute { source, target } => {
                self.modulation_matrix.remove_route(source, target);
            }
            AudioCommand::SetMacroKnob { index, value } => {
                if value.is_finite() {
                    let slot = (index as usize) & MACRO_KNOB_INDEX_MASK;
                    self.modulation_macros[slot] = value.clamp(MACRO_KNOB_MIN, MACRO_KNOB_MAX);
                }
            }
            AudioCommand::SetModulationLfoConfig(cfg) => {
                self.modulation_runtime.configure_lfo(cfg);
            }
            AudioCommand::SetTempoMap(map) => {
                if let Some(ref tempo_map) = map {
                    self.transport.bpm = tempo_map.bpm_at_beat(self.transport.position);
                }
                if let Some(old_map) = core::mem::replace(&mut self.transport.tempo_map, map) {
                    self.retire_deferred_drop(old_map.points);
                }
            }
            AudioCommand::SetAutomationMode { node_id, mode } => {
                self.handle_set_automation_mode(node_id, mode);
            }
            AudioCommand::SetTrackPreFaderNode {
                track_id,
                pre_fader_node,
            } => {
                self.set_track_pre_fader_node(track_id, pre_fader_node);
                rebuild = true;
            }

            // Transport commands
            cmd @ (AudioCommand::UpdateTransport(_)
            | AudioCommand::UpdateTransportConfig { .. }
            | AudioCommand::SetTransportPlaying(_)
            | AudioCommand::SetTransportTempo(_)
            | AudioCommand::SetAbletonLinkEnabled(_)
            | AudioCommand::SetTransportRecording(_)
            | AudioCommand::MidiClockTick(_)
            | AudioCommand::MtcQuarterFrame(_)) => {
                self.handle_transport_command(cmd);
            }

            // Track/clip management commands
            cmd @ (AudioCommand::PlayClip { .. }
            | AudioCommand::RecordClip { .. }
            | AudioCommand::AssignTrackToVcaGroup { .. }
            | AudioCommand::SetTrackFrozen { .. }
            | AudioCommand::SetTrackFrozenCache { .. }
            | AudioCommand::SelectCompingTake { .. }) => {
                self.handle_track_management_command(cmd);
            }

            // Feature-gated commands
            #[cfg(feature = "all_modules")]
            AudioCommand::UpdateArranger(state) => {
                self.handle_update_arranger(state);
                rebuild = true;
            }
            #[cfg(feature = "all_modules")]
            AudioCommand::UpdateAutomation(curves) => {
                let targets_changed = self.arranger.state.automation_curves.len() != curves.len()
                    || self
                        .arranger
                        .state
                        .automation_curves
                        .iter()
                        .zip(curves.iter())
                        .any(|(old_c, new_c)| {
                            old_c.node_target != new_c.node_target
                                || old_c.target_param != new_c.target_param
                        });
                let old_curves =
                    core::mem::replace(&mut self.arranger.state.automation_curves, curves);
                push_to_gc_queue(
                    self.automation_gc_queue.as_ref(),
                    &mut self.deferred_drop_producer,
                    self.deferred_drop_consumer.as_mut(),
                    old_curves,
                );
                if targets_changed {
                    rebuild = true;
                }
            }
            #[cfg(feature = "all_modules")]
            AudioCommand::PlayScene { scene_index } => {
                self.handle_play_scene(scene_index);
            }
            #[cfg(feature = "all_modules")]
            AudioCommand::BackToArrangement => {
                self.handle_back_to_arrangement();
            }
            #[cfg(feature = "all_modules")]
            AudioCommand::SeparateStems {
                node_id,
                model_path,
            } => {
                self.handle_separate_stems(node_id, &model_path);
            }
            #[cfg(not(feature = "all_modules"))]
            AudioCommand::PlayScene { .. }
            | AudioCommand::BackToArrangement
            | AudioCommand::SeparateStems { .. } => {}

            cmd @ (AudioCommand::StartRecording { .. }
            | AudioCommand::StopRecording { .. }
            | AudioCommand::ToggleReverse { .. }
            | AudioCommand::LoadSamples
            | AudioCommand::EnableRetroactiveRecording { .. }
            | AudioCommand::CaptureRetroactiveToPad { .. }
            | AudioCommand::SetFlexData(_, _)
            | AudioCommand::ToggleSampleReverse(_)
            | AudioCommand::SetChokeGroup(_, _)
            | AudioCommand::SetPadLink(_, _)
            | AudioCommand::DumpRetrospectiveMidi) => {
                self.handle_sampler_command(cmd);
            }
        }
        if rebuild {
            self.pending_rebuild = true;
        }
        rebuild
    }

    /// Handles transport-related commands (play, tempo, recording, sync).
    #[inline(never)]
    fn handle_transport_command(&mut self, cmd: AudioCommand) {
        const F64_ABS_BITS_MASK: u64 = i64::MAX as u64;

        const fn time_sig_slices_eq_soft_free(
            a: &[(f64, u16, u16)],
            b: &[(f64, u16, u16)],
        ) -> bool {
            if a.len() != b.len() {
                return false;
            }
            let mut i = 0;
            while i < a.len() {
                let (ba, na, da) = a[i];
                let (bb, nb, db) = b[i];
                let ba_bits = ba.to_bits();
                let bb_bits = bb.to_bits();
                let beats_eq = ba_bits == bb_bits || ((ba_bits | bb_bits) & F64_ABS_BITS_MASK) == 0;
                if !beats_eq || na != nb || da != db {
                    return false;
                }
                i += 1;
            }
            true
        }

        match cmd {
            AudioCommand::UpdateTransport(t) => {
                let stopped = !t.playing;
                let prev = core::mem::replace(&mut self.transport, t);
                self.retire_deferred_drop(prev.time_sig_map);
                if let Some(old_map) = prev.tempo_map {
                    self.retire_deferred_drop(old_map.points);
                }
                if let Some(ref map) = self.transport.tempo_map {
                    self.transport.bpm = map.bpm_at_beat(self.transport.position);
                }
                self.sync_transport_position_and_samples();
                if stopped {
                    self.on_transport_stopped_automation();
                }
            }
            AudioCommand::UpdateTransportConfig {
                playback_speed,
                time_sig_map,
                loop_enabled,
                loop_start,
                loop_end,
                smpte_frame_rate,
                smpte_offset_seconds,
            } => {
                self.transport.playback_speed = playback_speed;
                if !alloc::sync::Arc::ptr_eq(&self.transport.time_sig_map, &time_sig_map)
                    && !time_sig_slices_eq_soft_free(
                        self.transport.time_sig_map.as_slice(),
                        time_sig_map.as_slice(),
                    )
                {
                    let prev_map =
                        core::mem::replace(&mut self.transport.time_sig_map, time_sig_map);
                    self.retire_deferred_drop(prev_map);
                } else {
                    self.retire_deferred_drop(time_sig_map);
                }
                self.transport.loop_enabled = loop_enabled;
                self.transport.loop_start = loop_start;
                self.transport.loop_end = loop_end;
                self.transport.smpte_frame_rate = smpte_frame_rate;
                self.transport.smpte_offset_seconds = smpte_offset_seconds;
            }
            AudioCommand::SetTransportPlaying(playing) => {
                self.transport.playing = playing;
                if playing {
                    if let Some(ref map) = self.transport.tempo_map {
                        self.transport.bpm = map.bpm_at_beat(self.transport.position);
                    }
                } else {
                    self.on_transport_stopped_automation();
                }
                #[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
                if self.link_sync.is_enabled() {
                    self.link_sync.publish_local_transport(
                        playing,
                        self.transport.position,
                        f64::from(self.transport.bpm),
                    );
                }
            }
            AudioCommand::SetTransportTempo(bpm) => {
                self.apply_transport_tempo_change(bpm);
                #[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
                if self.link_sync.is_enabled() {
                    self.link_sync
                        .publish_local_tempo(f64::from(self.transport.bpm));
                }
            }
            AudioCommand::SetAbletonLinkEnabled(enabled) => {
                #[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
                {
                    self.link_sync.set_enabled(enabled);
                    if enabled {
                        self.link_sync.publish_local_transport(
                            self.transport.playing,
                            self.transport.position,
                            f64::from(self.transport.bpm),
                        );
                    }
                }
                #[cfg(not(all(
                    feature = "std",
                    not(any(target_arch = "wasm32", target_os = "none"))
                )))]
                {
                    _ = enabled;
                }
            }
            AudioCommand::SetTransportRecording(recording) => {
                self.transport.recording = recording;
            }
            AudioCommand::MidiClockTick(now_us) => {
                if let Some(bpm) = self.midi_clock_sync.process_tick(now_us) {
                    self.apply_transport_tempo_change(bpm);
                }
            }
            AudioCommand::MtcQuarterFrame(_msg) => {}
            _ => {}
        }
    }

    // ── Hot real-time per-command handlers ──────────────────────────────

    #[inline(never)]
    fn handle_update_param(&mut self, id: NodeId, name: Cow<'static, str>, val: f32) {
        let mut leftover_name = Some(name);
        if let Some(&dense_id) = self.node_id_to_dense.get(&id) {
            let param_ref_is_bypass = leftover_name
                .as_deref()
                .is_some_and(|s| s == PARAM_BYPASS_NAME);
            let mut bypass_changed = false;
            if let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut()) {
                let was_bypassed = node.is_bypassed();
                let name_str = leftover_name.as_deref().unwrap_or("");
                let prev_val = if self.undo_queue.is_some() {
                    node.get_parameter(name_str)
                } else {
                    None
                };
                node.set_parameter(name_str, DataValue::Control(val));
                if param_ref_is_bypass {
                    let bypassed = val >= BYPASS_ACTIVE_THRESHOLD;
                    node.set_bypass(bypassed);
                    node.handle_message(GraphMessage::SetBypass(bypassed));
                }
                bypass_changed = node.is_bypassed() != was_bypassed;
                if let Some(undo_q) = &self.undo_queue
                    && let Some(DataValue::Control(old_v)) = prev_val
                    && let Some(owned_or_borrowed) = leftover_name.take()
                    && let Err(e) = undo_q.push(UndoAction::ParamUpdated {
                        node_id: id,
                        name: owned_or_borrowed,
                        old_value: old_v,
                        new_value: val,
                    })
                {
                    crate::logging::error!("Failed to push ParamUpdated to undo queue: {e:?}");
                    if let UndoAction::ParamUpdated { name: returned, .. } = e {
                        leftover_name = Some(returned);
                    }
                }
            }
            if param_ref_is_bypass {
                let bypassed = val >= BYPASS_ACTIVE_THRESHOLD;
                let internal = self
                    .nodes
                    .get(dense_id)
                    .and_then(Option::as_deref)
                    .is_some_and(Self::node_uses_internal_smoothed_bypass);
                self.record_engine_node_bypass(dense_id, id, bypassed && !internal);
            }
            if param_ref_is_bypass || bypass_changed {
                self.recompute_active_nodes_preserving_master_fx_bypass();
            }
            if self.node_latency_differs(dense_id) {
                self.recalculate_latency_compensation();
            }
        } else {
            crate::logging::warn!("UpdateParam: NodeId {id:?} not found");
        }
        if let Some(Cow::Owned(owned_str)) = leftover_name {
            self.retire_deferred_drop(owned_str);
        }
    }

    /// Applies a scalar control parameter directly to an active node by its dense slot index,
    /// bypassing command-queue marshaling and `NodeId` hash lookup while preserving exact
    /// bypass-smoothing, active-node recomputation, and latency-compensation invariants.
    ///
    /// Returns `false` if `dense_id` does not reference an active node.
    #[inline]
    pub fn set_node_parameter_direct(
        &mut self,
        dense_id: crate::graph::DenseNodeId,
        id: NodeId,
        param_name: &str,
        val: f32,
    ) -> bool {
        let Some(Some(node)) = self.nodes.get_mut(dense_id) else {
            return false;
        };
        let param_ref_is_bypass = param_name == PARAM_BYPASS_NAME;
        let was_bypassed = node.is_bypassed();
        node.set_parameter(param_name, DataValue::Control(val));
        if param_ref_is_bypass {
            let bypassed = val >= BYPASS_ACTIVE_THRESHOLD;
            node.set_bypass(bypassed);
            node.handle_message(GraphMessage::SetBypass(bypassed));
        }
        let bypass_changed = node.is_bypassed() != was_bypassed;
        if param_ref_is_bypass {
            let bypassed = val >= BYPASS_ACTIVE_THRESHOLD;
            let internal = self
                .nodes
                .get(dense_id)
                .and_then(Option::as_deref)
                .is_some_and(Self::node_uses_internal_smoothed_bypass);
            self.record_engine_node_bypass(dense_id, id, bypassed && !internal);
        }
        if param_ref_is_bypass || bypass_changed {
            self.recompute_active_nodes_preserving_master_fx_bypass();
        }
        if self.node_latency_differs(dense_id) {
            self.recalculate_latency_compensation();
        }
        true
    }

    fn handle_set_slice_regions_boxed(
        &mut self,
        id: NodeId,
        slices: alloc::boxed::Box<[(f32, f32)]>,
    ) {
        #[cfg(feature = "super-nodes")]
        if let Some(&dense_id) = self.node_id_to_dense.get(&id)
            && let Some(Some(node)) = self.nodes.get_mut(dense_id)
            && let Some(sampler) = node
                .as_any_mut()
                .downcast_mut::<crate::modules::sampler::SamplerNode>()
        {
            sampler.set_slices_from_slice(&slices);
        } else {
            crate::logging::warn!("SetSliceRegions: SamplerNode {id:?} not found");
        }
        #[cfg(not(feature = "super-nodes"))]
        crate::logging::warn!(
            "SetSliceRegions: super-nodes feature disabled for {id:?} ({} slices)",
            slices.len()
        );
        self.retire_deferred_drop(slices);
    }

    #[cfg(feature = "super-nodes")]
    fn handle_set_slice_regions_inline(
        &mut self,
        id: NodeId,
        offset: usize,
        total_len: usize,
        regions: &[(f32, f32)],
    ) {
        if let Some(&dense_id) = self.node_id_to_dense.get(&id)
            && let Some(Some(node)) = self.nodes.get_mut(dense_id)
            && let Some(sampler) = node
                .as_any_mut()
                .downcast_mut::<crate::modules::sampler::SamplerNode>()
        {
            sampler.set_slices_batch_inline(offset, total_len, regions);
        } else {
            crate::logging::warn!("SetSliceRegionsInline: SamplerNode {id:?} not found");
        }
    }

    #[inline(never)]
    fn handle_update_node_parameter(
        &mut self,
        id: NodeId,
        name: Cow<'static, str>,
        val: DataValue,
    ) {
        if let DataValue::Control(v) = val {
            self.handle_update_param(id, name, v);
            return;
        }
        if let Some(&dense_id) = self.node_id_to_dense.get(&id) {
            let mut bypass_changed = false;
            if let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut()) {
                let was_bypassed = node.is_bypassed();
                node.set_parameter(&name, val);
                bypass_changed = node.is_bypassed() != was_bypassed;
            }
            if bypass_changed {
                self.compute_active_nodes_for_subsystems();
            }
            if self.node_latency_differs(dense_id) {
                self.recalculate_latency_compensation();
            }
        } else {
            crate::logging::warn!("UpdateNodeParameter: NodeId {id:?} not found");
        }
    }

    #[inline(never)]
    fn handle_update_param_indexed(&mut self, id: NodeId, idx: u32, val: f32) {
        if let Some(&dense_id) = self.node_id_to_dense.get(&id) {
            let mut bypass_changed = false;
            if let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut()) {
                let was_bypassed = node.is_bypassed();
                node.set_parameter_fast(idx, val);
                bypass_changed = node.is_bypassed() != was_bypassed;
            }
            self.modulation_runtime
                .update_tracked_base_param_value(dense_id, idx, val);
            self.on_automation_set_param(dense_id, idx, val);
            if bypass_changed {
                self.compute_active_nodes_for_subsystems();
            }
            if self.node_latency_differs(dense_id) {
                self.recalculate_latency_compensation();
            }
        } else {
            crate::logging::warn!("UpdateParamIndexed: NodeId {id:?} not found");
        }
    }

    #[inline(never)]
    fn handle_set_gain(&mut self, id: NodeId, val: f32) {
        if let Some(&dense_id) = self.node_id_to_dense.get(&id) {
            if let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut()) {
                let prev_val = if self.undo_queue.is_some() {
                    node.get_parameter("gain")
                } else {
                    None
                };
                node.set_parameter("gain", DataValue::Control(val));
                if let Some(undo_q) = &self.undo_queue
                    && let Some(DataValue::Control(old_v)) = prev_val
                    && let Err(e) = undo_q.push(UndoAction::ParamUpdated {
                        node_id: id,
                        name: "gain".into(),
                        old_value: old_v,
                        new_value: val,
                    })
                {
                    crate::logging::error!("Failed to push ParamUpdated to undo queue: {e:?}");
                }
            }
        } else {
            crate::logging::warn!("SetGain: NodeId {id:?} not found");
        }
    }

    #[inline(never)]
    fn handle_set_string_parameter(&mut self, id: NodeId, name: &str, val: &str) {
        if let Some(&dense_id) = self.node_id_to_dense.get(&id) {
            if let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut()) {
                node.set_string_parameter(name, val);
            }
        } else {
            crate::logging::warn!("SetStringParameter: NodeId {id:?} not found");
        }
    }

    pub(super) fn arm_master_disconnect_fade(&mut self) {
        if self.last_output_samples.iter().any(|s| s.abs() > 1e-5) {
            self.master_disconnect_fade_remaining = self.master_disconnect_fade_total.max(1);
        }
    }

    fn handle_set_master_output(&mut self, id: Option<NodeId>) {
        if let Some(uuid) = id {
            if let Some(&dense) = self.node_id_to_dense.get(&uuid) {
                self.master_output_node = Some(dense);
                self.pending_master_output_node = None;
                self.master_disconnect_fade_remaining = 0;
            } else {
                self.pending_master_output_node = id;
            }
        } else {
            let was_connected = self.master_output_node.is_some();
            self.master_output_node = None;
            self.pending_master_output_node = None;
            if was_connected {
                self.arm_master_disconnect_fade();
            }
        }
    }

    #[inline(never)]
    fn handle_send_node_message(&mut self, id: NodeId, msg: GraphMessage) {
        if let Some(dense_id) = self.resolve_dense_id(id) {
            if let GraphMessage::SetBypass(bypassed) = msg {
                let mut internal = false;
                if let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut()) {
                    internal = Self::node_uses_internal_smoothed_bypass(node.as_ref());
                    node.set_bypass(bypassed);
                    node.handle_message(msg);
                }
                self.record_engine_node_bypass(dense_id, id, bypassed && !internal);
                self.recompute_active_nodes_preserving_master_fx_bypass();
                if self.node_latency_differs(dense_id) {
                    self.recalculate_latency_compensation();
                }
            } else {
                match msg {
                    GraphMessage::UpdateSequencer(mut boxed_seq) => {
                        let handled_in_place = if let Some(Some(node)) =
                            self.nodes.get_mut(dense_id)
                            && let Some(seq) =
                                node.as_any_mut()
                                    .downcast_mut::<crate::modules::sequencer::SequencerNode>()
                        {
                            seq.swap_sequencer_data_in_place(&mut boxed_seq);
                            true
                        } else {
                            false
                        };
                        if handled_in_place {
                            self.retire_deferred_drop(boxed_seq);
                        } else if let Some(Some(node)) = self.nodes.get_mut(dense_id) {
                            node.handle_message(GraphMessage::UpdateSequencer(boxed_seq));
                        } else {
                            self.retire_deferred_drop(boxed_seq);
                        }
                    }
                    GraphMessage::UpdateClipLauncher(mut boxed_state) => {
                        let handled_in_place = if let Some(Some(node)) =
                            self.nodes.get_mut(dense_id)
                            && let Some(clip_node) = node
                                .as_any_mut()
                                .downcast_mut::<crate::modules::clip_launcher::ClipLauncherNode>(
                            ) {
                            clip_node.swap_state_in_place(&mut boxed_state);
                            true
                        } else {
                            false
                        };
                        if handled_in_place {
                            self.retire_deferred_drop(boxed_state);
                        } else if let Some(Some(node)) = self.nodes.get_mut(dense_id) {
                            node.handle_message(GraphMessage::UpdateClipLauncher(boxed_state));
                        } else {
                            self.retire_deferred_drop(boxed_state);
                        }
                    }
                    GraphMessage::SetSlices { slices } => {
                        #[cfg(feature = "super-nodes")]
                        let handled_in_place = if let Some(Some(node)) =
                            self.nodes.get_mut(dense_id)
                            && let Some(sampler) =
                                node.as_any_mut()
                                    .downcast_mut::<crate::modules::sampler::SamplerNode>()
                        {
                            sampler.set_slices_from_slice(&slices);
                            true
                        } else {
                            false
                        };
                        #[cfg(not(feature = "super-nodes"))]
                        let handled_in_place = false;
                        if handled_in_place {
                            self.retire_deferred_drop(slices);
                        } else if let Some(Some(node)) = self.nodes.get_mut(dense_id) {
                            node.handle_message(GraphMessage::SetSlices { slices });
                        } else {
                            self.retire_deferred_drop(slices);
                        }
                    }
                    GraphMessage::SetSliceGains { gains } => {
                        #[cfg(feature = "super-nodes")]
                        let handled_in_place = if let Some(Some(node)) =
                            self.nodes.get_mut(dense_id)
                            && let Some(sampler) =
                                node.as_any_mut()
                                    .downcast_mut::<crate::modules::sampler::SamplerNode>()
                        {
                            sampler.set_slice_gains_from_slice(&gains);
                            true
                        } else {
                            false
                        };
                        #[cfg(not(feature = "super-nodes"))]
                        let handled_in_place = false;
                        if handled_in_place {
                            self.retire_deferred_drop(gains);
                        } else if let Some(Some(node)) = self.nodes.get_mut(dense_id) {
                            node.handle_message(GraphMessage::SetSliceGains { gains });
                        } else {
                            self.retire_deferred_drop(gains);
                        }
                    }
                    other_msg => {
                        let mut displaced_export: Option<alloc::vec::Vec<f32>> = None;
                        if let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut()) {
                            let mut handled_looper_export = false;
                            let gc_payload = if let GraphMessage::Custom(ref arc) = other_msg {
                                if let Some(
                                    crate::modules::live_looper::LiveLooperCommand::ExportToSlotWithBuffer {
                                        slot,
                                        buffer,
                                    },
                                ) = arc
                                    .as_any()
                                    .downcast_ref::<crate::modules::live_looper::LiveLooperCommand>()
                                    && let Some(looper) = node
                                        .as_any_mut()
                                        .downcast_mut::<crate::modules::live_looper::LiveLooperNode>()
                                {
                                    displaced_export =
                                        looper.queue_export_with_buffer(*slot, buffer);
                                    handled_looper_export = true;
                                }
                                Some(arc.clone())
                            } else {
                                None
                            };
                            if handled_looper_export {
                                drop(other_msg);
                            } else {
                                node.handle_message(other_msg);
                            }
                            if let Some(payload) = gc_payload {
                                push_to_gc_queue(
                                    self.custom_msg_gc_queue.as_ref(),
                                    &mut self.deferred_drop_producer,
                                    self.deferred_drop_consumer.as_mut(),
                                    payload,
                                );
                            }
                        } else if let GraphMessage::Custom(arc) = other_msg {
                            push_to_gc_queue(
                                self.custom_msg_gc_queue.as_ref(),
                                &mut self.deferred_drop_producer,
                                self.deferred_drop_consumer.as_mut(),
                                arc,
                            );
                        }
                        if let Some(old_export) = displaced_export {
                            self.retire_deferred_drop(old_export);
                        }
                    }
                }
            }
        } else {
            match msg {
                GraphMessage::UpdateSequencer(boxed_seq) => self.retire_deferred_drop(boxed_seq),
                GraphMessage::UpdateClipLauncher(boxed_state) => {
                    self.retire_deferred_drop(boxed_state);
                }
                GraphMessage::SetSlices { slices } => self.retire_deferred_drop(slices),
                GraphMessage::SetSliceGains { gains } => self.retire_deferred_drop(gains),
                GraphMessage::Custom(arc) => push_to_gc_queue(
                    self.custom_msg_gc_queue.as_ref(),
                    &mut self.deferred_drop_producer,
                    self.deferred_drop_consumer.as_mut(),
                    arc,
                ),
                _ => {}
            }
            crate::logging::warn!("SendNodeMessage: NodeId {id:?} not found");
        }
    }

    /// Recomputes subsystem reachability (preserving bypassed `PureProcessor` audio FX at
    /// `master_output_node` via [`Self::compute_active_nodes_for_subsystems`]).
    #[inline]
    pub(crate) fn recompute_active_nodes_preserving_master_fx_bypass(&mut self) {
        self.compute_active_nodes_for_subsystems();
    }

    /// Returns `true` for lookahead dynamics modules that handle `GraphMessage::SetBypass`
    /// internally with sample-smoothed dry/wet crossfade while keeping fixed PDC latency.
    #[inline]
    #[must_use]
    pub(crate) fn node_uses_internal_smoothed_bypass(node: &dyn crate::graph::GraphNode) -> bool {
        let any = node.as_any();
        any.is::<crate::modules::limiter::LimiterNode>()
            || any.is::<crate::modules::multiband_compressor::MultibandCompressorNode>()
    }

    /// Pre-allocates and resets the universal bypass entry for a newly spawned node.
    #[cold]
    pub(crate) fn init_node_bypass_slot(&mut self, id: NodeId) {
        let Some(dense_id) = self.resolve_dense_id(id) else {
            return;
        };
        if dense_id >= self.node_bypass_entries.len() {
            self.node_bypass_entries.resize(
                dense_id + 1,
                crate::engine::state::NodeBypassEntry::default(),
            );
        }
        self.node_bypass_entries[dense_id] = crate::engine::state::NodeBypassEntry {
            owner: id,
            bypassed: false,
            rendered_once: false,
        };
        if dense_id >= self.node_bypass_fades.len() {
            self.node_bypass_fades.resize(dense_id + 1, 0.0);
        } else {
            self.node_bypass_fades[dense_id] = 0.0;
        }
    }

    /// Clears the universal bypass slot when a node is removed (`0` RT allocations).
    #[inline]
    pub(crate) fn clear_node_bypass_slot(&mut self, id: NodeId) {
        if let Some(dense_id) = self.resolve_dense_id(id)
            && let Some(entry) = self.node_bypass_entries.get_mut(dense_id)
            && entry.owner == id
        {
            *entry = crate::engine::state::NodeBypassEntry::default();
        }
    }

    /// Updates the pre-allocated engine bypass flag for `(dense_id, id)` with zero RT allocations.
    ///
    /// If the node has not yet rendered its first audio block, snaps `node_bypass_fades[dense_id]`
    /// immediately so nodes spawned with `bypass: true` emit exact dry signal from frame 0.
    #[inline]
    pub(crate) fn record_engine_node_bypass(
        &mut self,
        dense_id: crate::graph::DenseNodeId,
        id: NodeId,
        bypassed: bool,
    ) {
        let mut snap_initial = false;
        if let Some(entry) = self.node_bypass_entries.get_mut(dense_id) {
            let rendered_once = entry.owner == id && entry.rendered_once;
            *entry = crate::engine::state::NodeBypassEntry {
                owner: id,
                bypassed,
                rendered_once,
            };
            snap_initial = !rendered_once;
        }
        if snap_initial && let Some(fade) = self.node_bypass_fades.get_mut(dense_id) {
            *fade = if bypassed { 1.0 } else { 0.0 };
        }
    }

    /// Returns `true` when `(dense_id, id)` has an active engine-level bypass flag.
    #[inline]
    #[must_use]
    pub(crate) fn is_engine_node_bypassed(
        &self,
        dense_id: crate::graph::DenseNodeId,
        id: NodeId,
    ) -> bool {
        self.node_bypass_entries
            .get(dense_id)
            .is_some_and(|entry| entry.bypassed && entry.owner == id)
    }

    /// Returns `true` when `dense_id` currently requires engine-level bypass or crossfade handling.
    #[inline]
    #[must_use]
    pub(crate) fn has_active_engine_bypass_or_fade(
        &self,
        dense_id: crate::graph::DenseNodeId,
    ) -> bool {
        let byp = self
            .dense_to_id
            .get(dense_id)
            .is_some_and(|&id| self.is_engine_node_bypassed(dense_id, id));
        let fading = self
            .node_bypass_fades
            .get(dense_id)
            .is_some_and(|&f| f > 0.001);
        byp || fading
    }

    /// Marks `(dense_id, id)` as having rendered at least one block so subsequent bypass toggles
    /// smoothly crossfade rather than hard-snapping.
    #[inline]
    pub(crate) fn mark_node_bypass_rendered(
        &mut self,
        dense_id: crate::graph::DenseNodeId,
        id: NodeId,
    ) {
        if let Some(entry) = self.node_bypass_entries.get_mut(dense_id)
            && entry.owner == id
        {
            entry.rendered_once = true;
        }
    }
}
