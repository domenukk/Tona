use alloc::{format, string::String, vec::Vec};

use super::{AudioRuntime, apply_declick_cosine_envelope};
use crate::lens::values::format_clean_number;

fn slice_stereo_peaks(raw: &[f32], ch: usize) -> [f32; 2] {
    let mut peak_l = 0.0_f32;
    let mut peak_r = 0.0_f32;
    for frame in raw.chunks(ch.max(1)) {
        if let Some(&s0) = frame.first() {
            let l = s0.abs();
            peak_l = peak_l.max(l);
            let r = frame.get(1).map_or(l, |s1| s1.abs());
            peak_r = peak_r.max(r);
        }
    }
    [peak_l, peak_r]
}

/// Records a `Touch` automation gesture on `target_var.param_name` and appends a `100 ms`
/// release return ramp back to `baseline_val` as a valid `Tona` AST statement (`Track AL.2`).
#[must_use]
pub fn record_touch_automation_release(
    track_source: &str,
    target_var: &str,
    param_name: &str,
    (touch_beat, touch_val): (f64, f64),
    (release_beat, baseline_val): (f64, f64),
    unit: &str,
) -> String {
    let unit_suffix = unit.trim().trim_start_matches('.').to_ascii_lowercase();
    let touch_beat_str = format_clean_number(touch_beat.max(0.0));
    let rel_beat_str = format_clean_number(release_beat.max(touch_beat));
    let start_str = format!("{}{}", format_clean_number(touch_val), unit_suffix);
    let end_str = format!("{}{}", format_clean_number(baseline_val), unit_suffix);

    let mut out = String::with_capacity(track_source.len() + 192);
    out.push_str(track_source);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("at(");
    out.push_str(&touch_beat_str);
    out.push_str("beats) { ");
    out.push_str(target_var);
    out.push('.');
    out.push_str(param_name);
    out.push_str(" = ");
    out.push_str(&start_str);
    out.push_str(" }\n");
    out.push_str("at(");
    out.push_str(&rel_beat_str);
    out.push_str("beats) { ");
    out.push_str(target_var);
    out.push('.');
    out.push_str(param_name);
    out.push_str(" = ");
    out.push_str(&start_str);
    out.push_str(" -> ");
    out.push_str(&end_str);
    out.push_str(" over 100ms #smooth }\n");
    out
}

impl AudioRuntime {
    /// Ensures the persistent secondary `cue_solo_runtime` is initialized from `self.current_graph`
    /// once outside the per-block real-time loop (`Track AE.2`).
    pub fn ensure_cue_solo_runtime(&mut self) -> bool {
        let Some(ref graph) = self.current_graph else {
            return false;
        };
        if self.cue_solo_runtime.is_none() {
            let mut cue_rt = Self::new(self.sample_rate);
            cue_rt.enable_spectrum = false;
            cue_rt.sync_mode = super::SyncParticipationMode::FreeCueSolo;
            let mut cue_graph = graph.clone();
            if cue_graph.loop_length_beats < 64.0 {
                cue_graph.loop_length_beats = 64.0;
            }
            cue_rt.load_graph(cue_graph, false);
            cue_rt.ensure_events_cover_duration(64.0);
            cue_rt.play();
            self.cue_solo_runtime = Some(alloc::boxed::Box::new(cue_rt));
            self.cue_needs_declick = true;
        }
        true
    }

    /// Resolves `(track_name, final_output_node_id)` pairs strictly for mixer tracks (excluding
    /// terminal sinks, internal helper/fader/filter/FX nodes, and non-audio modulator/visualizer nodes).
    #[must_use]
    pub(crate) fn resolve_mixer_track_output_nodes(
        compiled: &crate::types::CompiledGraph,
        name_to_node_id: &hashbrown::HashMap<String, audio_engine::graph::NodeId>,
    ) -> Vec<(String, audio_engine::graph::NodeId)> {
        let mut tracks = Vec::new();
        for (name, cfg) in &compiled.nodes {
            if crate::types::constants::is_terminal_node(name)
                || name.starts_with('_')
                || name.starts_with("mod_")
                || name.ends_with("_fader")
                || name.ends_with("_filter")
                || name.contains("_fx_")
                || name.contains("_send_")
            {
                continue;
            }
            if compiled
                .connections
                .iter()
                .any(|c| c.source_id == *name && c.is_modulation)
            {
                continue;
            }
            let canonical = crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type);
            let is_user_bus = cfg.params.contains_key("bus_members");
            if crate::audio_engine_bridge::is_control_or_utility_module(&canonical)
                || crate::evaluator::routing_graph::is_non_audio_sink_module(&cfg.module_type)
                || matches!(
                    cfg.module_type.to_ascii_lowercase().as_str(),
                    "lfo"
                        | "adsr"
                        | "envelope"
                        | "envfollow"
                        | "envelopefollower"
                        | "env_follower"
                        | "random"
                        | "sampleandhold"
                        | "sample_and_hold"
                        | "macro"
                        | "macronode"
                        | "macro_node"
                        | "videoout"
                        | "video_out"
                        | "visualizer"
                        | "masterbus"
                )
                || (canonical == crate::types::constants::MODULE_MIXER && !is_user_bus)
            {
                continue;
            }
            let has_incoming_audio = !is_user_bus
                && compiled
                    .connections
                    .iter()
                    .any(|c| c.target_id == *name && !c.is_modulation && c.target_param.is_none());
            if has_incoming_audio {
                continue;
            }
            if !is_user_bus
                && !crate::evaluator::routing_graph::is_generator_module(&cfg.module_type)
            {
                continue;
            }
            let mut tail_name = name.clone();
            let mut visited = hashbrown::HashSet::new();
            while visited.insert(tail_name.clone()) {
                let next_opt = compiled
                    .connections
                    .iter()
                    .find(|c| {
                        let target_audio_in_degree = compiled
                            .connections
                            .iter()
                            .filter(|edge| {
                                edge.target_id == c.target_id
                                    && !edge.is_modulation
                                    && edge.target_param.is_none()
                            })
                            .count();
                        c.source_id == tail_name
                            && !c.is_modulation
                            && c.target_param.is_none()
                            && target_audio_in_degree <= 1
                            && !c.target_id.starts_with('_')
                            && !crate::types::constants::is_terminal_node(&c.target_id)
                            && !c.target_id.contains("_send_")
                            && !compiled.nodes.get(&c.target_id).is_some_and(|n| {
                                crate::evaluator::routing_graph::is_non_audio_sink_module(
                                    &n.module_type,
                                ) || n.params.contains_key("bus_members")
                                    || crate::audio_engine_bridge::resolve_canonical_module(
                                        &n.module_type,
                                    ) == crate::types::constants::MODULE_MIXER
                            })
                    })
                    .map(|c| c.target_id.clone());
                if let Some(next_id) = next_opt {
                    tail_name = next_id;
                } else {
                    break;
                }
            }
            let fader_tail = alloc::format!("{tail_name}_fader");
            let fader_root = alloc::format!("{name}_fader");
            if let Some(&final_node_id) = name_to_node_id
                .get(&fader_tail)
                .or_else(|| name_to_node_id.get(&fader_root))
                .or_else(|| name_to_node_id.get(&tail_name))
                .or_else(|| name_to_node_id.get(name))
            {
                tracks.push((name.clone(), final_node_id));
            }
        }
        tracks.sort_by(|a, b| a.0.cmp(&b.0));
        tracks
    }

    /// Registers mixer track final output nodes in `state.track_output_nodes` with
    /// `TrackOutputRouting::DirectToDisk(final_node_id)` and caches `mixer_track_outputs`.
    pub(crate) fn sync_mixer_track_output_nodes(
        compiled: &crate::types::CompiledGraph,
        name_to_node_id: &hashbrown::HashMap<String, audio_engine::graph::NodeId>,
        state: &mut audio_engine::engine::AudioThreadState,
        mixer_track_outputs: &mut Vec<(String, audio_engine::graph::NodeId)>,
        retained_mixer_buffers: &mut Vec<(usize, audio_engine::graph::DataValue)>,
    ) {
        let resolved = Self::resolve_mixer_track_output_nodes(compiled, name_to_node_id);
        state.track_output_nodes.clear();
        state.track_output_routings.clear();
        for (idx, (_track_name, final_node_id)) in resolved.iter().enumerate() {
            state.track_output_nodes.insert(idx, *final_node_id);
            state.track_output_routings.insert(
                idx,
                audio_engine::track::TrackOutputRouting::DirectToDisk(*final_node_id),
            );
        }
        if retained_mixer_buffers.capacity() < resolved.len() {
            retained_mixer_buffers.reserve(resolved.len() - retained_mixer_buffers.capacity());
        }
        *mixer_track_outputs = resolved;
        state.pending_rebuild = true;
    }

    /// Runs a DSP slice while retaining only the registered mixer track final output buffers
    /// across `process_finish_only` so `capture_node_track_peaks` can inspect them on-demand.
    pub(crate) fn process_slice_retaining_mixer_track_buffers(
        context: &mut audio_engine::offline_renderer::OfflineRenderContext,
        interleaved: &mut [f32],
        retained_mixer_buffers: &mut Vec<(usize, audio_engine::graph::DataValue)>,
    ) {
        let cmd_sender = context.command_sender();
        let cmd_rx = cmd_sender.receiver();
        context
            .state
            .process_without_finish(interleaved, None, &cmd_rx);
        retained_mixer_buffers.clear();
        for &out_node_id in context.state.track_output_nodes.values() {
            if let Some(&dense_id) = context.state.node_id_to_dense.get(&out_node_id)
                && let Some(Some(alloc)) = context.state.node_allocations.get(dense_id)
            {
                for out in &alloc.outputs {
                    if let audio_engine::engine::types::BufferRef::Audio(buf_idx) = *out {
                        if let Some(slot) = context.state.buffers.get_mut(buf_idx)
                            && let Some(val @ audio_engine::graph::DataValue::Audio(_)) =
                                slot.take()
                        {
                            retained_mixer_buffers.push((buf_idx, val));
                        }
                        break;
                    }
                }
            }
        }
        context.state.process_finish_only(interleaved);
        for (buf_idx, val) in retained_mixer_buffers.drain(..) {
            if let Some(slot) = context.state.buffers.get_mut(buf_idx) {
                *slot = Some(val);
            }
        }
    }

    /// Computes on-demand per-track stereo peaks `[peak_l, peak_r]` from the final output buffers
    /// of cached mixer tracks only when `capture_telemetry_frame` is called.
    #[must_use]
    pub(super) fn capture_node_track_peaks(&self) -> hashbrown::HashMap<String, [f32; 2]> {
        let mut peaks = hashbrown::HashMap::new();
        if !self.is_running {
            return peaks;
        }
        for (track_name, final_node_id) in &self.mixer_track_outputs {
            let Some(&dense_id) = self.context.state.node_id_to_dense.get(final_node_id) else {
                continue;
            };
            let Some(Some(alloc)) = self.context.state.node_allocations.get(dense_id) else {
                continue;
            };
            for out in &alloc.outputs {
                if let audio_engine::engine::types::BufferRef::Audio(buf_idx) = *out {
                    if let Some(Some(audio_engine::graph::DataValue::Audio(buf))) =
                        self.context.state.buffers.get(buf_idx)
                    {
                        peaks.insert(
                            track_name.clone(),
                            slice_stereo_peaks(buf.as_raw(), buf.channels()),
                        );
                    }
                    break;
                }
            }
        }
        peaks
    }

    /// Returns the active collaborative transport synchronization mode (`Track AE.2`).
    #[must_use]
    pub const fn sync_participation_mode(&self) -> super::SyncParticipationMode {
        self.sync_mode
    }

    /// Returns the current playhead position in beats of the private `FreeCueSolo` (`Outputs 3/4`) runtime.
    #[must_use]
    pub fn cue_current_beat(&self) -> f64 {
        self.cue_solo_runtime
            .as_ref()
            .map_or(self.current_beat, |cue_rt| cue_rt.current_beat)
    }

    /// Alias for [`Self::cue_current_beat`] returning the private `FreeCueSolo` playhead beat.
    #[must_use]
    pub fn cue_solo_beat(&self) -> f64 {
        self.cue_current_beat()
    }

    /// Performs a warm pre-rolled seek on the persistent `FreeCueSolo` (`Outputs 3/4`) runtime
    /// without disturbing `self.current_beat` on the shared master lockstep transport (`Track AE.2`).
    pub fn seek_cue_solo(&mut self, target_beat: f64, tail_beats: f64) {
        if !self.ensure_cue_solo_runtime() {
            return;
        }
        if let Some(ref mut cue_rt) = self.cue_solo_runtime {
            cue_rt.ensure_events_cover_duration(target_beat + 16.0);
            if !cue_rt.is_running {
                cue_rt.play();
            }
            cue_rt.seek_to_beat_warm(target_beat, tail_beats);
            self.cue_needs_declick = true;
        }
    }

    /// Renders the next continuous block of private Cue Bus audio (`Outputs 3/4`) in-place on
    /// the persistent `cue_solo_runtime` with zero graph clones or warm seeks, advancing
    /// `cue_current_beat()` monotonically across consecutive blocks (`Track AE.2`).
    pub fn process_cue_solo_into(&mut self, out_l: &mut [f32], out_r: &mut [f32]) -> f64 {
        let frames = out_l.len().min(out_r.len());
        if frames == 0 || !self.ensure_cue_solo_runtime() {
            out_l.fill(0.0);
            out_r.fill(0.0);
            return self.current_beat;
        }
        let needs_declick = self.cue_needs_declick;
        self.cue_needs_declick = false;
        if let Some(ref mut cue_rt) = self.cue_solo_runtime {
            if !cue_rt.is_running {
                cue_rt.play();
            }
            cue_rt.process(&mut out_l[..frames], &mut out_r[..frames]);
            if needs_declick {
                apply_declick_cosine_envelope(&mut out_l[..frames], &mut out_r[..frames], true);
            }
            cue_rt.current_beat
        } else {
            self.current_beat
        }
    }

    /// Renders `frames` of local Cue Bus audio (`Outputs 3/4`) at `solo_beat` in
    /// [`super::SyncParticipationMode::FreeCueSolo`] without disturbing the master lockstep playhead (`Track AE.2`).
    ///
    /// Reuses the persistent `cue_solo_runtime` across consecutive blocks; only triggers a warm seek
    /// when `cue_solo_runtime` is uninitialized or when `solo_beat` jumps discontinuously from `cue_current_beat()`.
    pub fn render_cue_solo_block(&mut self, solo_beat: f64, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let count = frames.max(1);
        let mut cue_l = alloc::vec![0.0_f32; count];
        let mut cue_r = alloc::vec![0.0_f32; count];
        if !self.ensure_cue_solo_runtime() {
            return (cue_l, cue_r);
        }
        let current_cue_beat = self.cue_current_beat();
        if (current_cue_beat - solo_beat).abs() > 1e-3 {
            self.seek_cue_solo(solo_beat, 1.0);
        }
        let _cue_beat = self.process_cue_solo_into(&mut cue_l, &mut cue_r);
        (cue_l, cue_r)
    }

    /// Associated helper delegating to [`record_touch_automation_release`] (`Track AL.2`).
    #[must_use]
    pub fn record_touch_automation_release(
        track_source: &str,
        target_var: &str,
        param_name: &str,
        touch_point: (f64, f64),
        release_point: (f64, f64),
        unit: &str,
    ) -> String {
        record_touch_automation_release(
            track_source,
            target_var,
            param_name,
            touch_point,
            release_point,
            unit,
        )
    }

    /// Configures `DrumRackNode` pad slices and choke groups when `.slice_to_drum_rack(N)` was
    /// evaluated in `Tona` (`Track W.1`).
    pub(crate) fn configure_drum_rack_nodes(
        sample_bank: &hashbrown::HashMap<String, crate::runtime::types::SampleBuffer>,
        context: &mut crate::runtime::OfflineRenderContext,
        compiled: &crate::types::CompiledGraph,
        name_to_id: &hashbrown::HashMap<String, audio_engine::graph::NodeId>,
    ) {
        for (node_name, cfg) in &compiled.nodes {
            if cfg.module_type != crate::types::constants::MODULE_DRUM_RACK {
                continue;
            }
            let Some(slice_count) = cfg
                .params
                .get("slice_count")
                .or_else(|| cfg.params.get("slices"))
                .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f.round() as u64)))
            else {
                continue;
            };
            let choke_group = cfg
                .params
                .get("choke_group")
                .or_else(|| cfg.params.get("choke"))
                .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f.round() as u64)))
                .map(|g| g as u8)
                .or(Some(1));

            let Some(&node_id) = name_to_id.get(node_name) else {
                continue;
            };
            let Some(&dense_id) = context.state.node_id_to_dense.get(&node_id) else {
                continue;
            };
            let needs_drum_rack_swap = context
                .state
                .nodes
                .get(dense_id)
                .and_then(|opt| opt.as_ref())
                .is_some_and(|b| {
                    b.as_any()
                        .downcast_ref::<audio_engine::modules::drum_rack::DrumRackNode>()
                        .is_none()
                });
            if needs_drum_rack_swap {
                use audio_engine::graph::GraphNode as _;
                let mut rack_node = audio_engine::modules::drum_rack::DrumRackNode::new();
                rack_node.sample_rate = context.state.sample_rate as f32;
                let rack_def = rack_node.definition();
                if let Some(def_slot) = context.state.node_definitions.get_mut(dense_id) {
                    *def_slot = Some(rack_def);
                }
                if let Some(node_slot) = context.state.nodes.get_mut(dense_id) {
                    *node_slot = Some(alloc::boxed::Box::new(rack_node));
                }
            }
            let Some(Some(node_box)) = context.state.nodes.get_mut(dense_id) else {
                continue;
            };
            let Some(drum_rack) = node_box
                .as_any_mut()
                .downcast_mut::<audio_engine::modules::drum_rack::DrumRackNode>()
            else {
                continue;
            };
            drum_rack.sample_rate = context.state.sample_rate as f32;

            let sample_key = cfg
                .params
                .get("sample")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("amen.wav")
                .to_lowercase();
            let pcm: Vec<f32> = if let Some(buf) = sample_bank.get(&sample_key) {
                audio_engine::modules::drum_rack::downmix_and_resample_mono(
                    &buf.data,
                    buf.channels,
                    buf.sample_rate,
                    drum_rack.sample_rate,
                )
            } else {
                // Synthesize a 16-transient breakbeat buffer so `.slice_to_drum_rack(N)` works out-of-the-box
                let sr = drum_rack.sample_rate.max(8_000.0) as usize;
                let total_len = sr * 2;
                let n = (slice_count as usize).clamp(1, 64);
                let step = (total_len / n).max(64);
                let mut synth_break = alloc::vec![0.0_f32; total_len];
                for s_idx in 0..n {
                    let onset = s_idx * step;
                    for k in 0..step.min(1024) {
                        if onset + k < total_len {
                            let env = (-4.0 * (k as f32) / 1024.0).exp();
                            let phase = (k as f32) * 0.15 * ((s_idx % 4 + 1) as f32);
                            synth_break[onset + k] = phase.sin() * env * 0.85;
                        }
                    }
                }
                synth_break
            };
            let _sliced = drum_rack.slice_sample_to_pads(&pcm, slice_count as usize, choke_group);
        }
    }

    pub(crate) fn sync_registered_sample_to_active_graph(
        &mut self,
        name: &str,
        sample: &crate::runtime::types::SampleBuffer,
    ) {
        let Some(graph) = self.current_graph.clone() else {
            return;
        };
        let sender = self.context.command_sender();
        let node_entries: Vec<(String, audio_engine::graph::NodeId)> = self
            .name_to_node_id
            .iter()
            .map(|(n, id)| (n.clone(), *id))
            .collect();
        for (node_name, node_id) in node_entries {
            if let Some(node_config) = graph.nodes.get(&node_name) {
                let canonical = crate::runtime::resolve_canonical_module(&node_config.module_type);
                if canonical == crate::types::constants::MODULE_SAMPLER
                    || canonical == crate::types::constants::MODULE_WAVETABLE
                    || canonical == crate::types::constants::MODULE_GRANULAR
                {
                    self.load_sampler_or_wavetable_node(
                        node_id,
                        &canonical,
                        Some(node_config),
                        &sender,
                    );
                } else if canonical == crate::types::constants::MODULE_DRUM_MACHINE {
                    let references_sample = node_config
                        .params
                        .get("sample")
                        .or_else(|| node_config.params.get("file"))
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|s| s.eq_ignore_ascii_case(name));
                    if references_sample {
                        crate::runtime::send_audio_command!(
                            sender,
                            audio_engine::AudioCommand::LoadSample {
                                node_id,
                                note: 60,
                                data: alloc::sync::Arc::new(sample.data.clone()),
                                sample_rate: Some(sample.sample_rate),
                                channels: Some(sample.channels),
                                base_bpm: None,
                                layer: 0,
                            },
                            "register_sample:DrumMachine"
                        );
                    }
                }
            }
        }
        let cmd_rx = sender.receiver();
        let prev_rt = self.context.state.realtime_safety_checks;
        self.context.state.realtime_safety_checks = false;
        self.context.state.process_incoming_commands(&cmd_rx);
        Self::configure_drum_rack_nodes(
            &self.sample_bank,
            &mut self.context,
            &graph,
            &self.name_to_node_id,
        );
        self.context.state.realtime_safety_checks = prev_rt;
    }

    /// Commits the rolling [`Self::retroactive_midi`] capture buffer into `track_source`
    /// as a quantized `.play([...])` sequence (`Track AL.1`).
    #[must_use]
    pub fn capture_retroactive_midi_to_track(
        &self,
        track_source: &str,
        target_instrument: &str,
    ) -> (f64, String) {
        let (detected_bpm, play_stmt) = self.retroactive_midi.capture_to_tona(target_instrument);
        let mut updated = String::from(track_source);
        if !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(&play_stmt);
        updated.push('\n');
        (detected_bpm, updated)
    }

    /// Feeds an Ableton [`audio_engine::sync::link::LinkSession`] timeline beat at `now_micros`
    /// into [`Self::audio_pll`] and returns `(playback_rate_ratio, phase_error_ms)` (`Track AE.1`).
    pub fn sync_link_session_to_pll(
        &mut self,
        link: &audio_engine::sync::link::LinkSession,
        now_micros: u64,
        dt_seconds: f64,
    ) -> (f64, f64) {
        self.bpm = link.timeline.bpm.max(20.0);
        let link_beat = link.timeline.beat_at_time(now_micros);
        let quantum = link.timeline.quantum.max(1.0);
        let link_phase = link.timeline.phase_at_time(now_micros);
        let local_phase = self.current_beat.rem_euclid(quantum);
        let mut phase_diff_beats = link_phase - local_phase;
        if phase_diff_beats > quantum * 0.5 {
            phase_diff_beats -= quantum;
        } else if phase_diff_beats < -quantum * 0.5 {
            phase_diff_beats += quantum;
        }
        let target_beat = self.current_beat + phase_diff_beats;
        let ratio = self.sync_pll_to_master_beat(target_beat, 0.0, dt_seconds.max(1e-4));
        let advance_beats = (dt_seconds * (self.bpm / 60.0)) * ratio;
        self.current_beat += advance_beats;
        if (link_beat - self.current_beat).abs() > 2.0 {
            self.current_beat = link_beat;
        }
        let end_micros = now_micros + (dt_seconds.max(0.0) * 1_000_000.0).round() as u64;
        let mut residual_beats =
            link.timeline.phase_at_time(end_micros) - self.current_beat.rem_euclid(quantum);
        if residual_beats > quantum * 0.5 {
            residual_beats -= quantum;
        } else if residual_beats < -quantum * 0.5 {
            residual_beats += quantum;
        }
        let residual_ms = residual_beats.abs() * (60_000.0 / self.bpm);
        (ratio, residual_ms)
    }
}

#[cfg(test)]
mod tests;
