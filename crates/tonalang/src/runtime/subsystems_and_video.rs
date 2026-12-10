//! Subsystem activation mask management, per-node bypass controls, and GPU-accelerated
//! offline video export (`Track R.1`–`R.6`).

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
use alloc::string::String;
use alloc::vec::Vec;

use audio_engine::{RenderSubsystemMask, commands::AudioCommand};

use super::{AudioRuntime, types::AutomationCurve};
use crate::types::{CompiledGraph, constants::is_terminal_node};

const SECONDS_PER_MINUTE_F64: f64 = 60.0;
const MIN_CURVE_VALUE_BPM: f64 = 1.0;
const MIN_EFFECTIVE_BPM: f64 = 20.0;
const TEMPO_SUBSTEP_BEATS: f64 = 1.0 / 32.0;
const TEMPO_KNOT_EPS_BEATS: f64 = 1.0e-9;
const TEMPO_HORIZON_PAD_BEATS: f64 = 4.0;
const TRANSPORT_TARGET_ID: &str = "transport";
const PARAM_BPM_ID: &str = "bpm";

/// Piecewise master tempo integrator matching [`AudioRuntime`]'s runtime automation evaluator.
///
/// Precomputes cumulative `(beat, seconds)` knots across master `bpm` automation curves (`=`,
/// linear `->`, smooth/ease/exp shapes, supersession, and post-curve terminal hold) while
/// fast-pathing constant-tempo songs in `O(1)` with zero heap allocations.
#[derive(Debug, Clone)]
pub struct MasterTempoMap {
    base_bpm: f64,
    bpm_curves: Vec<AutomationCurve>,
    knots: Vec<(f64, f64)>,
}

impl MasterTempoMap {
    /// Builds a [`MasterTempoMap`] from `base_bpm` and pre-parsed `automations` (with
    /// `superseded_at_beat` already populated) covering at least `[0.0, horizon_beats]`.
    #[must_use]
    pub fn from_automations(
        base_bpm: f64,
        automations: &[AutomationCurve],
        horizon_beats: f64,
    ) -> Self {
        let safe_base = if base_bpm.is_finite() && base_bpm >= MIN_CURVE_VALUE_BPM {
            base_bpm.max(MIN_EFFECTIVE_BPM)
        } else {
            120.0
        };
        let bpm_curves: Vec<AutomationCurve> = automations
            .iter()
            .filter(|c| {
                (is_terminal_node(&c.target_id)
                    || c.target_id == TRANSPORT_TARGET_ID
                    || c.target_id.eq_ignore_ascii_case(PARAM_BPM_ID))
                    && c.parameter == PARAM_BPM_ID
            })
            .cloned()
            .collect();
        let mut map = Self {
            base_bpm: safe_base,
            bpm_curves,
            knots: Vec::new(),
        };
        if !map.bpm_curves.is_empty() {
            let max_curve_beat = map.bpm_curves.iter().fold(0.0_f64, |acc, c| {
                let end = if c.end_beat.is_finite() {
                    c.end_beat.max(0.0)
                } else {
                    0.0
                };
                acc.max(end)
            });
            let safe_horizon = if horizon_beats.is_finite() && horizon_beats > 0.0 {
                horizon_beats
            } else {
                0.0
            };
            let max_beat = safe_horizon.max(max_curve_beat) + TEMPO_HORIZON_PAD_BEATS;
            map.rebuild_knots(max_beat);
        }
        map
    }

    /// Builds a [`MasterTempoMap`] directly from a [`CompiledGraph`].
    #[must_use]
    pub fn from_graph(graph: &CompiledGraph) -> Self {
        let mut curves: Vec<AutomationCurve> = graph
            .events
            .iter()
            .filter_map(super::types::parse_automation_event)
            .collect();
        super::types::mark_superseded_automations(&mut curves);
        Self::from_automations(graph.bpm, &curves, graph.loop_length_beats)
    }

    /// Returns `true` when no master BPM automation curves exist.
    #[must_use]
    pub const fn is_constant(&self) -> bool {
        self.bpm_curves.is_empty()
    }

    /// Returns the maximum tempo in BPM reached across `base_bpm` and all master BPM curves.
    #[must_use]
    pub fn max_bpm(&self) -> f64 {
        self.bpm_curves
            .iter()
            .fold(self.base_bpm, |acc, c| {
                let mut next = acc;
                if c.from.is_finite() {
                    next = next.max(f64::from(c.from));
                }
                if c.to.is_finite() {
                    next = next.max(f64::from(c.to));
                }
                next
            })
            .max(MIN_EFFECTIVE_BPM)
    }

    /// Evaluates the active master tempo in BPM at `beat` (`>= 20.0`, matching `process_slice`).
    #[must_use]
    pub fn bpm_at_beat(&self, beat: f64) -> f64 {
        let b = if beat.is_finite() { beat.max(0.0) } else { 0.0 };
        let mut active_bpm = self.base_bpm;
        for curve in &self.bpm_curves {
            if b + TEMPO_KNOT_EPS_BEATS < curve.start_beat {
                continue;
            }
            if b + TEMPO_KNOT_EPS_BEATS >= curve.superseded_at_beat {
                continue;
            }
            let eval_beat = b.min(curve.end_beat);
            let raw = curve.value_at_beat(eval_beat);
            let val = if curve.is_db {
                crate::automation_shape::db_ramp_value_to_linear(raw)
            } else {
                raw
            };
            if val.is_finite() && f64::from(val) > MIN_CURVE_VALUE_BPM {
                active_bpm = f64::from(val);
            }
        }
        active_bpm.max(MIN_EFFECTIVE_BPM)
    }

    /// Cumulative elapsed seconds from beat `0.0` to `beat`.
    #[must_use]
    pub fn seconds_at_beat(&self, beat: f64) -> f64 {
        let b = if beat.is_finite() { beat.max(0.0) } else { 0.0 };
        if self.is_constant() || self.knots.len() < 2 {
            return b * SECONDS_PER_MINUTE_F64 / self.base_bpm;
        }
        let &(last_b, last_s) = self.knots.last().unwrap_or(&(0.0, 0.0));
        if b >= last_b {
            let tail_bpm = self.bpm_at_beat(last_b + 1.0);
            return last_s + (b - last_b) * SECONDS_PER_MINUTE_F64 / tail_bpm;
        }
        let hi = self.knots.partition_point(|&(kb, _)| kb <= b);
        if hi == 0 {
            return 0.0;
        }
        let (b0, s0) = self.knots[hi - 1];
        let (b1, s1) = self.knots[hi];
        let span = b1 - b0;
        if span <= TEMPO_KNOT_EPS_BEATS {
            s0
        } else {
            s0 + (s1 - s0) * ((b - b0) / span).clamp(0.0, 1.0)
        }
    }

    /// Exact elapsed seconds across `[start_beat, end_beat]`.
    #[must_use]
    pub fn duration_secs_between(&self, start_beat: f64, end_beat: f64) -> f64 {
        let start = if start_beat.is_finite() {
            start_beat.max(0.0)
        } else {
            0.0
        };
        let end = if end_beat.is_finite() {
            end_beat.max(start)
        } else {
            start
        };
        (self.seconds_at_beat(end) - self.seconds_at_beat(start)).max(0.0)
    }

    /// Musical beat reached at `seconds` elapsed from beat `0.0`.
    #[must_use]
    pub fn beat_at_seconds(&self, seconds: f64) -> f64 {
        let s = if seconds.is_finite() {
            seconds.max(0.0)
        } else {
            0.0
        };
        if self.is_constant() || self.knots.len() < 2 {
            return s * self.base_bpm / SECONDS_PER_MINUTE_F64;
        }
        let &(last_b, last_s) = self.knots.last().unwrap_or(&(0.0, 0.0));
        if s >= last_s {
            let tail_bpm = self.bpm_at_beat(last_b + 1.0);
            return last_b + (s - last_s) * tail_bpm / SECONDS_PER_MINUTE_F64;
        }
        let hi = self.knots.partition_point(|&(_, ks)| ks <= s);
        if hi == 0 {
            return 0.0;
        }
        let (b0, s0) = self.knots[hi - 1];
        let (b1, s1) = self.knots[hi];
        let dt = s1 - s0;
        if dt <= 1.0e-12 {
            b0
        } else {
            b0 + (b1 - b0) * ((s - s0) / dt).clamp(0.0, 1.0)
        }
    }

    /// Musical beat reached after `duration_secs` starting from `start_beat`.
    #[must_use]
    pub fn beat_after_duration_secs(&self, start_beat: f64, duration_secs: f64) -> f64 {
        let start = if start_beat.is_finite() {
            start_beat.max(0.0)
        } else {
            0.0
        };
        let dur = if duration_secs.is_finite() {
            duration_secs.max(0.0)
        } else {
            0.0
        };
        self.beat_at_seconds(self.seconds_at_beat(start) + dur)
    }

    fn rebuild_knots(&mut self, max_beat: f64) {
        let mut breaks = alloc::vec![0.0_f64, max_beat.max(TEMPO_SUBSTEP_BEATS)];
        for c in &self.bpm_curves {
            for candidate in [c.start_beat, c.end_beat, c.superseded_at_beat] {
                if candidate.is_finite() && candidate > 0.0 && candidate < max_beat {
                    breaks.push(candidate);
                }
            }
        }
        breaks.sort_by(f64::total_cmp);
        breaks.dedup_by(|a, b| (*a - *b).abs() <= TEMPO_KNOT_EPS_BEATS);

        self.knots.clear();
        self.knots.push((0.0, 0.0));
        let mut cum_secs = 0.0_f64;
        for pair in breaks.windows(2) {
            let seg_start = pair[0];
            let seg_end = pair[1];
            let seg_len = seg_end - seg_start;
            if seg_len <= TEMPO_KNOT_EPS_BEATS {
                continue;
            }
            let steps = ((seg_len / TEMPO_SUBSTEP_BEATS) as usize).saturating_add(1);
            let step_beats = seg_len / (steps as f64);
            for idx in 0..steps {
                let b0 = seg_start + (idx as f64) * step_beats;
                let b1 = if idx + 1 == steps {
                    seg_end
                } else {
                    seg_start + ((idx + 1) as f64) * step_beats
                };
                let db = b1 - b0;
                // Evaluate strictly inside `(b0, b1)` via Simpson's rule so step changes at knot
                // boundaries never bleed across segments and linear/smooth curves integrate accurately.
                let eps = (db * 1.0e-6).min(1.0e-7);
                let bpm_l = self.bpm_at_beat(b0 + eps);
                let bpm_m = self.bpm_at_beat(f64::midpoint(b0, b1));
                let bpm_r = self.bpm_at_beat(b1 - eps);
                let dt =
                    (db * SECONDS_PER_MINUTE_F64 / 6.0) * (1.0 / bpm_l + 4.0 / bpm_m + 1.0 / bpm_r);
                cum_secs += dt.max(0.0);
                self.knots.push((b1, cum_secs));
            }
        }
    }
}

/// Output parameters for constant-RAM [`AudioRuntime::render_offline_with_video_streaming`].
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
#[derive(Debug, Clone, Copy)]
pub struct OfflineVideoStreamConfig<'a> {
    /// Total audio/video render duration in seconds.
    pub duration_secs: f32,
    /// Destination file path (`.y4m`, `.gif`, `.png`, or `.mp4`).
    pub video_path: &'a std::path::Path,
    /// Requested output resolution `(width, height)` in pixels.
    pub resolution: (u32, u32),
    /// Requested frame rate in Hz.
    pub fps: f32,
    /// Optional visual shader preset override (`None` uses the graph's declared palette).
    pub preset_override: Option<tona_video::VideoPreset>,
    /// Whether to activate external signal sinks (`OSC`/`DMX`/`MIDI`/`CV`/`SHM`) during render.
    pub enable_external_io: bool,
}

impl AudioRuntime {
    /// Updates the active [`RenderSubsystemMask`] and immediately recomputes backward
    /// transitive-closure reachability so disabled subsystems (and their dedicated upstream
    /// DSP chains) are pruned in `O(1)` per block.
    pub fn set_subsystem_mask(&mut self, mask: RenderSubsystemMask) {
        let sender = self.context.command_sender();
        if let Err(err) = sender.send(AudioCommand::SetSubsystemMask(mask)) {
            #[cfg(feature = "std")]
            std::eprintln!("[AudioRuntime::set_subsystem_mask] Failed to send command: {err:?}");
            #[cfg(not(feature = "std"))]
            tracing::error!(error = ?err, "[AudioRuntime::set_subsystem_mask] Failed to send command");
        }
        let rx = sender.receiver();
        self.context.state.process_incoming_commands(&rx);
    }

    /// Returns the currently active [`RenderSubsystemMask`].
    #[must_use]
    pub const fn subsystem_mask(&self) -> RenderSubsystemMask {
        self.context.state.subsystem_mask
    }

    /// Enables or disables a named subsystem (`"audio"`, `"video"`, `"external"`, `"ui"`) at runtime
    /// and immediately updates backward reachability pruning.
    pub fn set_subsystem_enabled(&mut self, subsystem_name: &str, enabled: bool) -> bool {
        let clean = subsystem_name
            .trim()
            .trim_start_matches('#')
            .trim_start_matches(':')
            .to_ascii_lowercase();
        let bit = match clean.as_str() {
            "audio" | "audio_out" | "master" => RenderSubsystemMask::AUDIO_OUT,
            "video" | "video_out" | "viz" | "gpu_video" => RenderSubsystemMask::VIDEO_OUT,
            "external" | "external_io" | "external_signals" | "osc" | "dmx" | "midi" | "cv"
            | "shm" | "net_dsp" => RenderSubsystemMask::EXTERNAL_SIGNAL_OUT,
            "ui" | "telemetry" | "ui_telemetry" | "visualizer" => RenderSubsystemMask::UI_TELEMETRY,
            _ => return false,
        };
        let mut mask = self.context.state.subsystem_mask;
        if enabled {
            mask.insert(bit);
        } else {
            mask.remove(bit);
        }
        self.set_subsystem_mask(mask);
        true
    }

    /// Toggles runtime bypass on a named graph node (`viz.bypass(true)`) and immediately
    /// recomputes active node reachability.
    pub fn set_node_bypass(&mut self, target_name: &str, bypass: bool) -> bool {
        let clean = target_name.trim();
        let Some(&node_id) = self
            .name_to_node_id
            .get(clean)
            .or_else(|| self.name_to_node_id.get(&clean.to_ascii_lowercase()))
        else {
            return false;
        };
        let sender = self.context.command_sender();
        if let Err(err) = sender.send(AudioCommand::SetNodeBypass(node_id, bypass)) {
            #[cfg(feature = "std")]
            std::eprintln!("[AudioRuntime::set_node_bypass] Failed to send command: {err:?}");
            #[cfg(not(feature = "std"))]
            tracing::error!(error = ?err, "[AudioRuntime::set_node_bypass] Failed to send command");
            return false;
        }
        let rx = sender.receiver();
        self.context.state.process_incoming_commands(&rx);
        true
    }

    /// Returns `true` if a named node is currently active (reachable from at least one enabled
    /// subsystem sink and not bypassed).
    #[must_use]
    pub fn is_node_active(&self, target_name: &str) -> bool {
        let clean = target_name.trim();
        let Some(&node_id) = self
            .name_to_node_id
            .get(clean)
            .or_else(|| self.name_to_node_id.get(&clean.to_ascii_lowercase()))
        else {
            return false;
        };
        let Some(&dense_id) = self.context.state.node_id_to_dense.get(&node_id) else {
            return false;
        };
        if let Some(Some(node)) = self.context.state.nodes.get(dense_id)
            && node.is_bypassed()
        {
            return false;
        }
        self.context
            .state
            .active_nodes
            .as_ref()
            .is_none_or(|mask| mask.get(dense_id).is_some_and(|&active| active))
    }

    /// Forwards string parameters (`target`, `path`, `address`, `port`, `name`, etc.) from a
    /// compiled [`crate::types::AudioNodeConfig`] to a spawned node via
    /// [`AudioCommand::SetStringParameter`].
    pub(crate) fn forward_node_string_parameters(
        &self,
        sender: &audio_engine::offline_renderer::OfflineCommandSender,
        node_id: audio_engine::NodeId,
        cfg: &crate::types::AudioNodeConfig,
    ) {
        let mut sorted: Vec<_> = cfg.params.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        for (k, v) in sorted {
            if let Some(s) = v.as_str()
                && (matches!(
                    k.as_str(),
                    "target"
                        | "target_addr"
                        | "host"
                        | "dest"
                        | "path"
                        | "address"
                        | "addr"
                        | "pattern"
                        | "address_pattern"
                        | "port"
                        | "device"
                        | "name"
                        | "shm_path"
                        | "segment"
                        | "server"
                        | "server_addr"
                        | "scl_data"
                        | audio_engine::modules::neural_amp::PARAM_MODEL_PATH
                        | audio_engine::modules::neural_amp::PARAM_NAM_JSON
                        | tona_studio_protocol::tonarack_patch::PARAM_PATCH
                ) || (cfg
                    .module_type
                    .eq_ignore_ascii_case(audio_engine::modules::names::MODULE_NEURAL_AMP)
                    && k.as_str() == audio_engine::modules::neural_amp::PARAM_MODEL))
            {
                let (wire_key, payload) =
                    if k.as_str() == tona_studio_protocol::tonarack_patch::PARAM_PATCH {
                        let Some(resolved) = self.resolve_patch_arg(s) else {
                            continue;
                        };
                        (k.clone(), resolved)
                    } else if matches!(
                        k.as_str(),
                        audio_engine::modules::neural_amp::PARAM_MODEL_PATH
                            | audio_engine::modules::neural_amp::PARAM_MODEL
                    ) && cfg
                        .module_type
                        .eq_ignore_ascii_case(audio_engine::modules::names::MODULE_NEURAL_AMP)
                    {
                        crate::lens::tonarack_patch::resolve_neural_amp_string_param(
                            s,
                            &self.workspace_patch_files,
                            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
                            self.patch_base_dir.as_deref(),
                        )
                    } else {
                        (k.clone(), alloc::string::ToString::to_string(s))
                    };
                if let Err(err) = sender.send(AudioCommand::SetStringParameter(
                    node_id,
                    alloc::borrow::Cow::Owned(wire_key),
                    payload,
                )) {
                    #[cfg(feature = "std")]
                    std::eprintln!(
                        "[AudioRuntime::forward_node_string_parameters] SetStringParameter({k}) failed: {err:?}"
                    );
                    #[cfg(not(feature = "std"))]
                    tracing::error!(
                        error = ?err,
                        param = %k,
                        "[AudioRuntime::forward_node_string_parameters] SetStringParameter failed"
                    );
                }
            }
        }
    }

    /// Renders offline stereo audio alongside lock-step GPU-computed video frames written to
    /// `video_path` (`.y4m`, `.gif`, `.png`, or `.mp4`) in **O(1) constant audio RAM**, streaming
    /// each 256-frame audio block into both the container's audio spool and `on_audio_chunk`.
    ///
    /// Returns the total number of GPU-rendered video frames written to `video_path`.
    ///
    /// # Errors
    /// Returns an error string if initializing the GPU video renderer, opening the target
    /// video file, dispatching a shader pass, spooling audio, invoking `on_audio_chunk`, or
    /// finalizing the video container fails.
    #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
    pub fn render_offline_with_video_streaming<F>(
        &mut self,
        config: OfflineVideoStreamConfig<'_>,
        mut on_audio_chunk: F,
    ) -> Result<u64, String>
    where
        F: FnMut(&[f32], &[f32]) -> Result<(), String>,
    {
        use audio_engine::{
            graph::{DataValue, ProcessContext},
            modules::video_out::{VideoOutNode, VisualFrameUniforms},
        };

        const MIN_VIDEO_DIM: u32 = 16;
        const MAX_VIDEO_WIDTH: u32 = 7680;
        const MAX_VIDEO_HEIGHT: u32 = 4320;
        const MIN_VIDEO_FPS: f32 = 1.0;
        const MAX_VIDEO_FPS: f32 = 240.0;
        const UNIFORM_RING_CAPACITY: usize = 512;
        const STEREO_CHANNELS: usize = 2;
        const MIN_AUDIO_SR_HZ: f32 = 8_000.0;

        let OfflineVideoStreamConfig {
            duration_secs,
            video_path,
            resolution,
            fps,
            preset_override,
            enable_external_io,
        } = config;

        let width = resolution.0.clamp(MIN_VIDEO_DIM, MAX_VIDEO_WIDTH) & !1;
        let height = resolution.1.clamp(MIN_VIDEO_DIM, MAX_VIDEO_HEIGHT) & !1;
        let fps = fps.clamp(MIN_VIDEO_FPS, MAX_VIDEO_FPS);

        let prev_mask = self.context.state.subsystem_mask;
        let mut export_mask = RenderSubsystemMask::OFFLINE_AUDIO_VIDEO;
        if enable_external_io {
            export_mask.insert(RenderSubsystemMask::EXTERNAL_SIGNAL_OUT);
        }
        self.set_subsystem_mask(export_mask);

        let (producer, mut consumer) =
            rtrb::RingBuffer::<VisualFrameUniforms>::new(UNIFORM_RING_CAPACITY);

        // Attach producer to an in-graph VideoOutNode if declared; else drive an inline master tap.
        let mut attached_in_graph = false;
        let mut detected_preset = tona_video::VideoPreset::CyberpunkSpectrum;
        let mut inline_tap: Option<VideoOutNode> = None;
        let mut producer_opt = Some(producer);

        let graph_video_palette: Option<f32> = self.current_graph.as_ref().and_then(|g| {
            g.nodes.values().find_map(|n| {
                if !n.module_type.eq_ignore_ascii_case("VideoOut") {
                    return None;
                }
                for key in ["palette", "preset", "scene", "style", "preset_id"] {
                    if let Some(val) = n.params.get(key) {
                        if let Some(num) = val.as_f64().filter(|v| v.is_finite()) {
                            return Some(num as f32);
                        }
                        if let Some(tag) = val.as_str() {
                            match tona_video::VideoPreset::from_name(
                                tag.trim().trim_start_matches('#'),
                            ) {
                                Ok(p) => return Some(p.preset_id() as f32),
                                Err(err) => {
                                    tracing::trace!(
                                        preset = %tag,
                                        error = %err,
                                        "Ignoring non-preset VideoOut tag"
                                    );
                                }
                            }
                        }
                    }
                }
                None
            })
        });

        for (&nid, &did) in &self.context.state.node_id_to_dense {
            if let Some(Some(node)) = self.context.state.nodes.get_mut(did)
                && let Some(video_node) = node.as_any_mut().downcast_mut::<VideoOutNode>()
            {
                let baseline_palette = self
                    .locked_param_baselines
                    .get(&(nid, String::from("palette")))
                    .copied()
                    .or(graph_video_palette)
                    .unwrap_or(video_node.palette);
                video_node.fps = fps;
                video_node.width = width as f32;
                video_node.height = height as f32;
                video_node.palette = baseline_palette;
                detected_preset =
                    tona_video::VideoPreset::from_id(baseline_palette.max(0.0).round() as u32);
                video_node.reset_impl();
                video_node.set_producer(producer_opt.take());
                attached_in_graph = true;
                break;
            }
        }

        if attached_in_graph {
            let video_node_ids: Vec<_> = self
                .context
                .state
                .node_id_to_dense
                .iter()
                .filter_map(|(&nid, &did)| {
                    self.context
                        .state
                        .nodes
                        .get(did)
                        .and_then(|s| s.as_ref())
                        .and_then(|n| n.as_any().downcast_ref::<VideoOutNode>())
                        .map(|_| nid)
                })
                .collect();
            let sender = self.context.command_sender();
            for nid in video_node_ids {
                for (k, v) in [
                    ("fps", fps),
                    ("width", width as f32),
                    ("height", height as f32),
                ] {
                    if let Err(e) = sender.send(AudioCommand::UpdateParam(
                        nid,
                        alloc::borrow::Cow::Borrowed(k),
                        v,
                    )) {
                        std::eprintln!(
                            "[render_offline_with_video_streaming] UpdateParam({k}) failed: {e:?}"
                        );
                    }
                }
                let effective_palette = preset_override.unwrap_or(detected_preset);
                if (preset_override.is_some()
                    || effective_palette != tona_video::VideoPreset::CyberpunkSpectrum)
                    && let Err(e) = sender.send(AudioCommand::UpdateParam(
                        nid,
                        alloc::borrow::Cow::Borrowed("palette"),
                        effective_palette.preset_id() as f32,
                    ))
                {
                    std::eprintln!(
                        "[render_offline_with_video_streaming] UpdateParam(palette) failed: {e:?}"
                    );
                }
            }
            let rx = sender.receiver();
            self.context.state.process_incoming_commands(&rx);
        } else {
            let mut tap = VideoOutNode::new(producer_opt.take());
            tap.fps = fps;
            tap.width = width as f32;
            tap.height = height as f32;
            let effective_palette = preset_override.unwrap_or(detected_preset);
            tap.palette = effective_palette.preset_id() as f32;
            for (k, v) in [
                ("fps", fps),
                ("width", width as f32),
                ("height", height as f32),
                ("palette", effective_palette.preset_id() as f32),
            ] {
                audio_engine::graph::GraphNode::set_parameter(&mut tap, k, DataValue::Control(v));
            }
            inline_tap = Some(tap);
        }

        let final_preset = preset_override.unwrap_or(detected_preset);
        let render_config = tona_video::VideoRenderConfig {
            width,
            height,
            fps,
            preset: final_preset,
        };
        let mut gpu_renderer = match tona_video::GpuVideoRenderer::new(render_config) {
            Ok(renderer) => renderer,
            Err(e) => {
                self.cleanup_video_export_mask(prev_mask, attached_in_graph);
                return Err(alloc::format!(
                    "Failed to initialize GPU video renderer: {e}"
                ));
            }
        };
        if let Some(video_node) = self.current_graph.as_ref().and_then(|g| {
            g.nodes.values().find(|n| {
                n.params.contains_key("custom_hooks_tmpl") || n.params.contains_key("custom_wgsl")
            })
        }) {
            let shader_res = if let Some(hooks_tmpl) = video_node
                .params
                .get("custom_hooks_tmpl")
                .and_then(serde_json::Value::as_str)
            {
                let has_2d = video_node
                    .params
                    .get("custom_has_2d")
                    .and_then(serde_json::Value::as_bool)
                    .is_some_and(|flag| flag);
                let has_sdf = video_node
                    .params
                    .get("custom_has_sdf")
                    .and_then(serde_json::Value::as_bool)
                    .is_some_and(|flag| flag);
                gpu_renderer
                    .set_custom_scene_hooks(hooks_tmpl, has_2d, has_sdf)
                    .map_err(|e| {
                        alloc::format!("Failed to compile custom Tona wgsl-tmpl shader hooks: {e}")
                    })
            } else if let Some(custom_wgsl) = video_node
                .params
                .get("custom_wgsl")
                .and_then(serde_json::Value::as_str)
            {
                gpu_renderer
                    .set_custom_scene_wgsl(custom_wgsl)
                    .map_err(|e| alloc::format!("Failed to compile custom Tona GPU shader: {e}"))
            } else {
                Ok(())
            };
            if let Err(err) = shader_res {
                self.cleanup_video_export_mask(prev_mask, attached_in_graph);
                return Err(err);
            }
        }

        let mut video_writer =
            match tona_video::VideoFileExporter::from_path(video_path, render_config) {
                Ok(w) => w,
                Err(e) => {
                    self.cleanup_video_export_mask(prev_mask, attached_in_graph);
                    return Err(alloc::format!("Failed to create video file: {e}"));
                }
            };
        let use_rgba_readback = video_writer.needs_rgba();
        let mut frame_buf = tona_video::RenderedVideoFrame::new(width, height);

        let total_frames =
            super::offline_render::checked_offline_frame_count(duration_secs, self.sample_rate);
        let scaled_vf = (f64::from(duration_secs).max(0.0) * f64::from(fps)).round();
        let target_video_frames = if scaled_vf.is_finite() && scaled_vf >= 1.0 {
            scaled_vf.min(f64::from(u32::MAX)) as u32
        } else {
            1
        };
        let start_beat = self.current_beat.max(0.0);
        let base_bpm = self.current_graph.as_ref().map_or(self.bpm, |g| g.bpm);
        let pre_map = MasterTempoMap::from_automations(
            base_bpm,
            &self.automations,
            start_beat + TEMPO_HORIZON_PAD_BEATS,
        );
        let upper_end_beat = start_beat
            + f64::from(duration_secs).max(0.0) * (pre_map.max_bpm() / SECONDS_PER_MINUTE_F64)
            + self.beats_per_bar.max(TEMPO_HORIZON_PAD_BEATS);
        self.ensure_events_cover_duration(upper_end_beat);
        let tempo_map =
            MasterTempoMap::from_automations(base_bpm, &self.automations, upper_end_beat);

        // Fixed O(1) stack scratch buffers — zero full-song audio Vec allocation.
        let mut block_l = [0.0_f32; super::offline_render::OFFLINE_PROCESS_BLOCK_FRAMES];
        let mut block_r = [0.0_f32; super::offline_render::OFFLINE_PROCESS_BLOCK_FRAMES];
        let audio_sample_rate = self.sample_rate.max(MIN_AUDIO_SR_HZ).round() as u32;

        let prev_realtime = self.context.state.realtime_safety_checks;
        let prev_auto_bypass = self.context.state.auto_bypass_active;
        let prev_enable_spectrum = self.enable_spectrum;
        self.context.state.realtime_safety_checks = false;
        self.context.state.auto_bypass_active = false;
        self.enable_spectrum = false;

        let mut frames_written = 0_u32;
        let mut last_emitted_uniforms: Option<VisualFrameUniforms> = None;
        self.play();

        let stream_res: Result<(), String> = (|| {
            let mut rendered = 0_u64;
            while rendered < total_frames {
                let n = (total_frames - rendered)
                    .min(super::offline_render::OFFLINE_PROCESS_BLOCK_FRAMES as u64)
                    as usize;
                block_l[..n].fill(0.0);
                block_r[..n].fill(0.0);
                self.process(&mut block_l[..n], &mut block_r[..n]);

                video_writer
                    .push_stereo_audio_chunk(&block_l[..n], &block_r[..n], audio_sample_rate)
                    .map_err(|e| alloc::format!("Video audio spool write error: {e}"))?;
                on_audio_chunk(&block_l[..n], &block_r[..n])?;

                if let Some(ref mut tap) = inline_tap {
                    let mut buf = self.context.state.pool.get_audio_buffer(n, STEREO_CHANNELS);
                    let raw = buf.as_raw_mut();
                    for i in 0..n {
                        raw[i * STEREO_CHANNELS] = block_l[i];
                        raw[i * STEREO_CHANNELS + 1] = block_r[i];
                    }
                    let mut inputs = self.context.state.pool.get_data_batch(1);
                    inputs.push(DataValue::Audio(buf));
                    let proc_ctx = ProcessContext {
                        sample_rate: f64::from(self.sample_rate),
                        transport: &self.context.state.transport,
                        channels: STEREO_CHANNELS,
                        delta_time: (n as f32) / self.sample_rate,
                        realtime_safety_checks: false,
                        ..ProcessContext::default()
                    };
                    let out_batch = audio_engine::graph::GraphNode::process_buffer(
                        tap,
                        inputs,
                        n,
                        &mut self.context.state.pool,
                        &proc_ctx,
                    );
                    out_batch.return_to_pool(&mut self.context.state.pool);
                }

                while let Ok(uniforms) = consumer.pop() {
                    if frames_written >= target_video_frames {
                        continue;
                    }
                    emit_gpu_video_frame(
                        &mut gpu_renderer,
                        &mut video_writer,
                        &mut frame_buf,
                        &uniforms,
                        use_rgba_readback,
                    )?;
                    last_emitted_uniforms = Some(uniforms);
                    frames_written += 1;
                }

                rendered += n as u64;
            }
            self.pause();

            while let Ok(uniforms) = consumer.pop() {
                if frames_written >= target_video_frames {
                    continue;
                }
                emit_gpu_video_frame(
                    &mut gpu_renderer,
                    &mut video_writer,
                    &mut frame_buf,
                    &uniforms,
                    use_rgba_readback,
                )?;
                last_emitted_uniforms = Some(uniforms);
                frames_written += 1;
            }

            if total_frames > 0 && frames_written < target_video_frames {
                let mut pad_uniforms = last_emitted_uniforms
                    .or_else(|| inline_tap.as_ref().map(|t| *t.last_frame()))
                    .unwrap_or_else(|| VisualFrameUniforms {
                        resolution: [width, height],
                        fps,
                        palette_id: final_preset.preset_id(),
                        bpm: self.bpm as f32,
                        ..VisualFrameUniforms::default()
                    });
                while frames_written < target_video_frames {
                    pad_uniforms.frame_index = frames_written;
                    pad_uniforms.time_seconds = (frames_written as f32) / fps;
                    pad_uniforms.beat_position = tempo_map
                        .beat_after_duration_secs(start_beat, f64::from(pad_uniforms.time_seconds))
                        as f32;
                    emit_gpu_video_frame(
                        &mut gpu_renderer,
                        &mut video_writer,
                        &mut frame_buf,
                        &pad_uniforms,
                        use_rgba_readback,
                    )?;
                    frames_written += 1;
                }
            }
            Ok(())
        })();

        self.pause();
        self.context.state.realtime_safety_checks = prev_realtime;
        self.context.state.auto_bypass_active = prev_auto_bypass;
        self.enable_spectrum = prev_enable_spectrum;
        self.cleanup_video_export_mask(prev_mask, attached_in_graph);

        stream_res?;
        video_writer
            .finish()
            .map_err(|e| alloc::format!("Video container finalize error: {e}"))?;
        Ok(u64::from(frames_written))
    }

    /// Renders offline stereo audio alongside lock-step GPU-computed video frames written to
    /// `video_path` (`.y4m`, `.gif`, `.png`, or `.mp4`), collecting stereo PCM into memory.
    ///
    /// Delegates to [`Self::render_offline_with_video_streaming`] for 100% identical frame/audio output.
    ///
    /// # Errors
    /// Returns an error string if initializing the GPU renderer, rendering, or finalizing fails.
    #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
    pub fn render_offline_with_video(
        &mut self,
        duration_secs: f32,
        video_path: &std::path::Path,
        resolution: (u32, u32),
        fps: f32,
        preset_override: Option<tona_video::VideoPreset>,
        enable_external_io: bool,
    ) -> Result<(Vec<f32>, Vec<f32>, u32), String> {
        let total =
            super::offline_render::checked_offline_frame_count(duration_secs, self.sample_rate);
        let init_cap =
            usize::try_from(total.min(super::offline_render::DEFAULT_OFFLINE_CHUNK_FRAMES as u64))
                .unwrap_or(super::offline_render::DEFAULT_OFFLINE_CHUNK_FRAMES);
        let mut left = Vec::with_capacity(init_cap);
        let mut right = Vec::with_capacity(init_cap);
        let frames_written = self.render_offline_with_video_streaming(
            OfflineVideoStreamConfig {
                duration_secs,
                video_path,
                resolution,
                fps,
                preset_override,
                enable_external_io,
            },
            |chunk_l, chunk_r| {
                let n = chunk_l.len().min(chunk_r.len());
                left.try_reserve(n)
                    .and_then(|()| right.try_reserve(n))
                    .map_err(|err| alloc::format!("Offline video audio reserve failed: {err}"))?;
                left.extend_from_slice(&chunk_l[..n]);
                right.extend_from_slice(&chunk_r[..n]);
                Ok(())
            },
        )?;
        Ok((left, right, frames_written.min(u64::from(u32::MAX)) as u32))
    }

    #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
    fn cleanup_video_export_mask(&mut self, prev_mask: RenderSubsystemMask, detach_in_graph: bool) {
        if detach_in_graph {
            for node in self.context.state.nodes.iter_mut().flatten() {
                if let Some(video_node) =
                    node.as_any_mut()
                        .downcast_mut::<audio_engine::modules::video_out::VideoOutNode>()
                {
                    video_node.set_producer(None);
                }
            }
        }
        self.set_subsystem_mask(prev_mask);
    }

    /// Performs bounded warm pre-roll up to `start_beat` (supporting both constant and ramped
    /// [`MasterTempoMap`] tempos) and returns the exact window duration in seconds for
    /// `[start_beat .. end_beat]`.
    pub(crate) fn prepare_offline_beat_window(
        &mut self,
        start_beat: f64,
        end_beat: f64,
        warm_tail_beats: f64,
    ) -> f32 {
        let start = if start_beat.is_finite() {
            start_beat.max(0.0)
        } else {
            0.0
        };
        let end = if end_beat.is_finite() {
            end_beat.max(start)
        } else {
            start
        };
        let warm_tail = if warm_tail_beats.is_finite() {
            warm_tail_beats.max(0.0)
        } else {
            0.0
        };
        let base_bpm = self.current_graph.as_ref().map_or(self.bpm, |g| g.bpm);
        let tempo_map = MasterTempoMap::from_automations(base_bpm, &self.automations, end);
        if start > 0.0 {
            if tempo_map.is_constant() || warm_tail <= TEMPO_KNOT_EPS_BEATS {
                self.bpm = tempo_map.bpm_at_beat((start - warm_tail).max(0.0));
                self.sync_engine_transport();
                self.seek_to_beat_warm(start, warm_tail);
                self.bpm = tempo_map.bpm_at_beat(start);
            } else {
                self.seek_to_beat_warm_variable_tempo(start, warm_tail, &tempo_map);
            }
        } else {
            self.seek_to_beat(0.0);
            self.bpm = tempo_map.bpm_at_beat(0.0);
        }
        self.sync_engine_transport();
        tempo_map.duration_secs_between(start, end) as f32
    }

    /// Streams an offline chapter window `[start_beat .. end_beat]` with bounded warm tail
    /// pre-roll (`warm_tail_beats`, supporting both constant and variable [`MasterTempoMap`] BPM)
    /// into `sink` in **O(1) constant chunk RAM** (`ML.106b`).
    ///
    /// # Errors
    /// Returns the first error yielded by `sink`; rendering stops immediately at that chunk.
    pub fn render_offline_window_streaming<E>(
        &mut self,
        start_beat: f64,
        end_beat: f64,
        warm_tail_beats: f64,
        chunk_frames: usize,
        sink: impl FnMut(&[f32], &[f32]) -> Result<(), E>,
    ) -> Result<u64, E> {
        let duration_secs = self.prepare_offline_beat_window(start_beat, end_beat, warm_tail_beats);
        self.render_offline_streaming(duration_secs, chunk_frames, sink)
    }

    /// Renders an offline chapter window `[start_beat .. end_beat]` with bounded warm tail
    /// pre-roll (`warm_tail_beats`, invoking [`Self::seek_to_beat_warm`] when `start_beat > 0.0`)
    /// so reverbs, delays, and sustained voices converge to the full-song state (`Track Q.2`).
    pub fn render_offline_window(
        &mut self,
        start_beat: f64,
        end_beat: f64,
        warm_tail_beats: f64,
    ) -> (Vec<f32>, Vec<f32>) {
        let duration_secs = self.prepare_offline_beat_window(start_beat, end_beat, warm_tail_beats);
        self.render_offline(duration_secs)
    }

    /// Ensures that every instrument's scheduled musical pattern and periodic automation
    /// loops seamlessly across the full `total_beats` span during offline video rendering.
    pub fn ensure_events_cover_duration(&mut self, total_beats: f64) {
        if total_beats <= 0.0 || self.sorted_events.is_empty() {
            return;
        }
        let bpb = self.beats_per_bar.max(0.25);

        let mut max_onset_by_target: hashbrown::HashMap<alloc::string::String, f64> =
            hashbrown::HashMap::new();
        let mut max_auto_horizon = 0.0_f64;
        let mut saw_automation = false;

        for ev in &self.sorted_events {
            if ev.event_type == crate::types::constants::EVENT_AUTOMATE {
                saw_automation = true;
                max_auto_horizon = max_auto_horizon.max(ev.time_in_beats + 0.05);
            } else if !ev.is_release() {
                let entry = max_onset_by_target
                    .entry(ev.target_id.clone())
                    .or_insert(0.0);
                if ev.time_in_beats > *entry {
                    *entry = ev.time_in_beats;
                }
            }
        }
        for curve in &self.automations {
            saw_automation = true;
            let curve_horizon = if curve.end_beat > curve.start_beat {
                (curve.end_beat - 1.0e-6).max(0.0)
            } else {
                curve.start_beat + 0.05
            };
            max_auto_horizon = max_auto_horizon.max(curve_horizon);
        }

        let orig_events = self.sorted_events.clone();
        let mut added_events = alloc::vec::Vec::new();

        for (target_id, max_onset) in &max_onset_by_target {
            let loop_beats = (((*max_onset + 0.05) / bpb).ceil().max(1.0)) * bpb;
            if total_beats <= loop_beats {
                continue;
            }
            let repeats = (total_beats / loop_beats).ceil() as usize;
            let target_events: alloc::vec::Vec<_> = orig_events
                .iter()
                .filter(|ev| {
                    ev.target_id == *target_id
                        && ev.event_type != crate::types::constants::EVENT_AUTOMATE
                })
                .collect();

            for rep in 1..=repeats {
                let offset = (rep as f64) * loop_beats;
                for &ev in &target_events {
                    if let Some(cloned) = clone_event_shifted(ev, offset, total_beats + bpb) {
                        added_events.push(cloned);
                    }
                }
            }
        }

        if saw_automation {
            let graph_loop = self
                .current_graph
                .as_ref()
                .map_or(0.0, |g| g.loop_length_beats);
            let song_loop_beats = if graph_loop > 0.0 {
                (((graph_loop - 1.0e-6).max(0.0) / bpb).ceil().max(1.0)) * bpb
            } else {
                0.0
            };
            let auto_loop_beats =
                (((max_auto_horizon / bpb).ceil().max(1.0)) * bpb).max(song_loop_beats);
            if total_beats > auto_loop_beats {
                let repeats = (total_beats / auto_loop_beats).ceil() as usize;
                let auto_events: alloc::vec::Vec<_> = orig_events
                    .iter()
                    .filter(|ev| ev.event_type == crate::types::constants::EVENT_AUTOMATE)
                    .collect();
                for rep in 1..=repeats {
                    let offset = (rep as f64) * auto_loop_beats;
                    for &ev in &auto_events {
                        if let Some(cloned) = clone_event_shifted(ev, offset, total_beats + bpb) {
                            added_events.push(cloned);
                        }
                    }
                }

                let orig_curves = self.automations.clone();
                for rep in 1..=repeats {
                    let offset = (rep as f64) * auto_loop_beats;
                    for c in &orig_curves {
                        if c.start_beat + offset <= total_beats {
                            let mut cloned = c.clone();
                            cloned.start_beat += offset;
                            cloned.end_beat += offset;
                            if cloned.superseded_at_beat.is_finite() {
                                cloned.superseded_at_beat += offset;
                            }
                            self.automations.push(cloned);
                        }
                    }
                }
                super::types::mark_superseded_automations(&mut self.automations);
                self.automation_epoch = self.automation_epoch.wrapping_add(1);
            }
        }

        if !added_events.is_empty() {
            self.sorted_events.extend(added_events);
            self.sorted_events.sort_by(|a, b| {
                a.time_in_beats
                    .partial_cmp(&b.time_in_beats)
                    .unwrap_or(core::cmp::Ordering::Equal)
            });
            self.invalidate_sorted_events_cache();
        }
    }
}

fn clone_event_shifted(
    ev: &crate::types::ScheduledEvent,
    offset: f64,
    max_beat: f64,
) -> Option<crate::types::ScheduledEvent> {
    let new_beat = ev.time_in_beats + offset;
    if new_beat > max_beat {
        return None;
    }
    let mut cloned = ev.clone();
    cloned.time_in_beats = new_beat;
    for key in [
        crate::types::constants::PARAM_START_BEAT,
        crate::types::constants::PARAM_END_BEAT,
    ] {
        if let Some(val) = cloned.params.get(key).and_then(serde_json::Value::as_f64) {
            cloned.params.insert(
                alloc::string::String::from(key),
                serde_json::Value::from(val + offset),
            );
        }
    }
    Some(cloned)
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
fn emit_gpu_video_frame(
    gpu_renderer: &mut tona_video::GpuVideoRenderer,
    video_writer: &mut tona_video::VideoFileExporter,
    frame_buf: &mut tona_video::RenderedVideoFrame,
    uniforms: &audio_engine::modules::video_out::VisualFrameUniforms,
    use_rgba_readback: bool,
) -> Result<(), String> {
    let rendered = if use_rgba_readback {
        gpu_renderer.render_frame_rgba_into(uniforms, frame_buf)
    } else {
        gpu_renderer.render_frame_yuv420_into(uniforms, frame_buf)
    };
    rendered.map_err(|e| alloc::format!("GPU frame render error: {e}"))?;
    video_writer
        .write_frame(frame_buf)
        .map_err(|e| alloc::format!("Video frame write error: {e}"))
}
