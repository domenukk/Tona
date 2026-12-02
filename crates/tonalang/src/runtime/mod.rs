//! High-Performance Audio Engine Native DSP Runtime in Rust.
//!
//! Direct bridge to `audio_engine`'s multi-core SIMD graph execution engine:
//! compiles `Tona` graphs into native `audio_engine` `GraphNodes` and executes
//! them with block-based SIMD vectorization and zero buffer duplication.

pub mod clock_sync;
pub mod fx;
mod graph_loader;
pub mod live_control;
pub mod live_morph;
pub mod mixer_ext;
pub mod offline_render;
pub mod subsystems_and_video;
pub mod types;
pub mod wire_crossfade;

use alloc::{
    borrow::Cow,
    string::{String, ToString},
    vec,
    vec::Vec,
};

pub use clock_sync::{
    AudioPllController, CLOCK_SYNC_WINDOW_LEN, ClockSyncFilter, ClockSyncSample,
    MAX_AUDIO_PLL_RATE_DELTA,
};
pub use fx::{AllPassFilter, CombFilter, compute_spectrum};
pub(crate) use graph_loader::beat_to_metronome_sample_pos;
use hashbrown::{HashMap, HashSet};
pub use live_control::{
    DECLICK_RAMP_SAMPLES, DEFAULT_WARM_SEEK_TAIL_BEATS, PunchInFxKind, QuantizedJoinPlan,
    RuntimeTelemetryFrame, SyncParticipationMode, TELEMETRY_SCOPE_SAMPLES, TELEMETRY_SPECTRUM_BINS,
    TIMING_KEYFRAME_WIRE_BYTES, apply_declick_cosine_envelope, record_touch_automation_release,
};
pub use live_morph::{LIVE_BEATS_PER_BAR, LiveMorphOptions};
pub use types::{AutomationCurve, SampleBuffer};

pub type TonaRuntime = AudioRuntime;

use audio_engine::{
    commands::AudioCommand,
    data_model::{MidiEvent, TimedMidiEvent},
    graph::{NodeId, ParamUnit},
    metronome::{MetronomeClickGenerator, db_to_linear_gain},
    offline_renderer::OfflineRenderContext,
};

use crate::{
    audio_engine_bridge::{
        module_registry, resolve_canonical_module, translate_runtime_param_updates,
    },
    types::{
        ActiveSourceSpanIndex, CompiledGraph, MacroScalingKind, MacroTargetBinding, ScheduledEvent,
        constants::DEFAULT_BPM,
    },
};

/// Atomic counter for audio command send failures across `std` and `no_std` builds.
/// Off-real-time `std` failures additionally log to `stderr`.
pub static AUDIO_CMD_ERROR_COUNT: core::sync::atomic::AtomicU32 =
    core::sync::atomic::AtomicU32::new(0);

macro_rules! send_audio_command {
    ($sender:expr, $cmd:expr) => {
        send_audio_command!($sender, $cmd, "live_control")
    };
    ($sender:expr, $cmd:expr, $label:expr) => {
        if let Err(_e) = $sender.send($cmd) {
            $crate::runtime::AUDIO_CMD_ERROR_COUNT
                .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            #[cfg(feature = "std")]
            if !audio_engine::safety::is_in_real_time_context() {
                std::eprintln!(
                    "[AudioRuntime] ERROR sending command ({}): {:?}",
                    $label,
                    _e
                );
            }
            #[cfg(not(feature = "std"))]
            tracing::error!(
                "[AudioRuntime] ERROR sending command ({}): {:?}",
                $label,
                _e
            );
        }
    };
}
pub(crate) use send_audio_command;

pub(crate) mod automation_cache;
pub mod control_slicing;
pub mod events;
pub mod mpe_allocator;
pub mod sampler_loader;
#[cfg(feature = "std")]
pub mod static_assets;
#[cfg(test)]
mod step_lock_tests;
pub mod voice_and_pitch_lock;
pub(crate) mod voice_phrase_rt;

#[cfg(feature = "std")]
pub use sampler_loader::{
    DEFAULT_WAVEFORM_PEAK_BINS, DiskSampleMetadata, UPLOADED_SAMPLES_DIR, compute_waveform_peaks,
    discover_disk_samples, resolve_sample_file_path, sample_decode_count, save_uploaded_sample,
    uploaded_samples_dir,
};
#[cfg(feature = "std")]
pub use static_assets::{
    CachedStaticAsset, MAX_STATIC_ASSET_CACHE_BYTES, StaticAssetCache, has_known_asset_extension,
    is_compressible_asset, load_or_cache_static_asset, mime_type_for_path,
    resolve_verified_file_under_base, sanitize_static_rel_path,
};

/// MIDI note that selects slice 0 on a sampler node.
pub(crate) const SAMPLER_SLICE_BASE_NOTE: u8 = 36;
/// Interleaved channels of the stereo render output.
const STEREO_CHANNELS: usize = 2;

/// Native Audio Runtime backed by `audio_engine`'s graph processor.
#[derive(Debug)]
pub struct AudioRuntime {
    pub sample_rate: f32,
    pub is_running: bool,
    pub current_graph: Option<CompiledGraph>,
    pub current_beat: f64,
    pub bpm: f64,
    pub beats_per_bar: f64,
    /// Active collaborative transport synchronization mode (`Track AE.2`).
    pub sync_mode: SyncParticipationMode,

    pub context: OfflineRenderContext,
    pub name_to_node_id: HashMap<String, NodeId>,
    pub sorted_events: Vec<ScheduledEvent>,
    pub next_event_idx: usize,
    /// Full sorted event list and automation curves from the most recent quantized hot-reload.
    pub pending_quantized_events: Option<(f64, Vec<ScheduledEvent>, Vec<AutomationCurve>)>,
    pub automations: Vec<AutomationCurve>,
    pub mpe_allocator: mpe_allocator::MpeChannelAllocator,
    pub active_glides: Vec<events::ActiveNoteGlide>,
    pub voice_syllable_cursors: HashMap<NodeId, usize>,
    pub voice_phrase_active_until_beat: HashMap<NodeId, f64>,
    pub locked_param_baselines: HashMap<(NodeId, String), f32>,
    /// `(node, port)` pairs a per-step lock currently holds away from their baseline.
    pub active_step_locks: HashSet<(NodeId, String)>,
    /// Engine port each spawned node exposes for a step-lock key (`cutoff`, `decay`, ...).
    pub(crate) step_lock_ports: HashMap<(NodeId, &'static str), String>,
    /// `(node, lock key or port, issue)` step-lock problems already reported.
    pub(crate) reported_step_lock_issues: HashSet<(NodeId, String, events::StepLockIssue)>,

    pub sample_bank: HashMap<String, SampleBuffer>,
    pub(crate) pre_resolved_samples: HashMap<String, sampler_loader::PreResolvedSample>,
    pub(crate) sampler_clip_meta: types::SamplerClipMetaMap,
    /// Pre-loaded polyphonic zone slots for multi-clip `Audio()` tracks (`0` RT `LoadSample` / collision-free crossfades).
    pub(crate) sampler_clip_zone_slots: Vec<sampler_loader::SamplerClipZoneSlot>,

    pub scope_buffer: Vec<f32>,
    pub scope_buffer_l: Vec<f32>,
    pub scope_buffer_r: Vec<f32>,
    pub spectrum_buffer: Vec<f32>,
    pub scope_write_idx: usize,
    pub enable_spectrum: bool,
    pub ewma_ms_per_beat_render: f64,
    pub(crate) render_cost_warm: bool,
    pub clock_sync: ClockSyncFilter,
    pub audio_pll: AudioPllController,
    pub wire_crossfade: Option<wire_crossfade::WireCrossfadeRamp>,
    pub current_serialized_wires: Vec<audio_engine::persistence::SerializedWire>,
    interleaved_scratch: Vec<f32>,
    pub(crate) rendered_frames: u64,
    engine_pass_count: u64,
    pub cue_solo_runtime: Option<alloc::boxed::Box<Self>>,
    pub cue_needs_declick: bool,
    pub retroactive_midi: crate::workspace::RetroactiveMidiCaptureBuffer,
    pub active_modulations: Vec<audio_engine::modulation::matrix::ModArcTelemetry>,
    pub modulation_bindings: Vec<ModulationParamBinding>,
    pub macro_values: [f32; 16],
    pub mixer_track_outputs: Vec<(String, NodeId)>,
    pub retained_mixer_buffers: Vec<(usize, audio_engine::graph::DataValue)>,
    /// Sample-accurate synthesized metronome click generator (`M22.1`).
    pub metronome: MetronomeClickGenerator,
    pub(crate) metronome_sample_pos: u64,
    /// Cached performance macro target bindings from the loaded [`CompiledGraph`] (`M22.1`).
    pub macro_bindings: HashMap<String, Vec<MacroTargetBinding>>,
    /// Upstream `ModMapNode` IDs feeding each `(target_node_id, lowercase_target_port)` (`R15-F01`).
    pub mod_map_targets: HashMap<(NodeId, String), Vec<NodeId>>,
    /// Explicit cable offset and output clamp bounds per absolute `ModMapNode` (`R17-F03`).
    pub(crate) mod_map_sync: HashMap<NodeId, ModMapCenterSync>,
    /// Pre-indexed $O(\log E + K)$ active source span lookup structure (`M22.1`).
    pub active_span_index: ActiveSourceSpanIndex,
    /// Captured hardware/client stereo input PCM frames for an active studio take (`M22.1`).
    pub recorded_input_pcm: Vec<(f32, f32)>,
    /// Monotonic epoch incremented on graph load/hot-reload to invalidate `automation_dispatch_cache`.
    pub(crate) graph_epoch: u64,
    /// Per-curve pre-resolved automation dispatch cache (`0` per-pass `String`/`ModuleRegistry` allocs).
    pub(crate) automation_dispatch_cache: Vec<Option<automation_cache::CachedAutomationDispatch>>,
    /// Reusable scratch buffer for static automation updates during a single pass.
    pub(crate) automation_static_scratch: Vec<(usize, usize, f32)>,
    /// Post-mix master Punch-In FX processor (engaged on `trigger_momentary_punch_in`, zero node-param clobbering).
    pub(crate) momentary_punch_in_fx:
        Option<alloc::boxed::Box<live_control::MasterPunchInFxProcessor>>,
    /// Fast guard indicating whether `current_graph` contains at least one `PitchLock` node.
    pub(crate) has_any_pitch_lock_node: bool,
    /// Precomputed downstream `(node_name, node_id, mode)` `PitchLock` chains keyed by source node (`0` RT allocs).
    pub(crate) downstream_pitch_lock_cache: HashMap<String, Vec<(String, NodeId, u8)>>,
    /// Pre-staged `"load_voice_phrase"` payloads keyed by `sample_ref` (`0` RT allocs, survives beat tiling & morphs).
    pub(crate) precomputed_voice_phrases:
        HashMap<String, voice_phrase_rt::PrecomputedVoicePhraseLoad>,
    /// Pre-allocated per-node `Voice(...)` runtime metadata updated without JSON/String allocs on RT.
    pub(crate) voice_node_runtime_state: HashMap<NodeId, voice_phrase_rt::VoiceNodeRuntimeState>,
    /// Active parsed microtonal tuning table (`tuning: 432hz | #19edo | #24edo | #31edo | #just`).
    pub(crate) active_tuning: Option<audio_engine::tuning::Tuning>,
    /// In-memory sidecar `TonaRack` patch files (`"patches/<track>.tonarack.json"` -> JSON).
    pub workspace_patch_files: alloc::collections::BTreeMap<String, String>,
    /// Optional workspace root directory used on native targets to resolve sidecar patch paths.
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub patch_base_dir: Option<std::path::PathBuf>,
}

/// Cached cable offset and parameter domain clamp for synchronizing [`audio_engine::modules::ModMapNode`]
/// `center` updates at runtime (`R17-F03`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ModMapCenterSync {
    pub offset: f32,
    pub lower: f32,
    pub upper: f32,
}

/// Binds a [`audio_engine::modulation::matrix::ModTargetId`] in the engine's `ModulationMatrix`
/// to a named `GraphNode` parameter in [`AudioRuntime`] (`Track X.1`).
#[derive(Debug, Clone)]
pub struct ModulationParamBinding {
    pub target: audio_engine::modulation::matrix::ModTargetId,
    pub node_name: String,
    pub param_name: String,
    pub base_normalized: f32,
    pub base_val: f32,
    pub scale: f32,
}

impl AudioRuntime {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let context = OfflineRenderContext::new(sample_rate as f64, 2);
        let metronome =
            MetronomeClickGenerator::with_config(sample_rate, DEFAULT_BPM, 4, 4, 0.0, false, 0);
        Self {
            sample_rate,
            is_running: false,
            current_graph: None,
            current_beat: 0.0,
            bpm: DEFAULT_BPM,
            beats_per_bar: 4.0,
            sync_mode: SyncParticipationMode::GlobalLockstep,
            context,
            name_to_node_id: HashMap::new(),
            sorted_events: Vec::new(),
            next_event_idx: 0,
            pending_quantized_events: None,
            automations: Vec::new(),
            mpe_allocator: mpe_allocator::MpeChannelAllocator::new(),
            active_glides: Vec::new(),
            voice_syllable_cursors: HashMap::new(),
            voice_phrase_active_until_beat: HashMap::new(),
            locked_param_baselines: HashMap::new(),
            active_step_locks: HashSet::new(),
            step_lock_ports: HashMap::new(),
            reported_step_lock_issues: HashSet::new(),
            sample_bank: HashMap::new(),
            pre_resolved_samples: HashMap::new(),
            sampler_clip_meta: types::SamplerClipMetaMap::default(),
            sampler_clip_zone_slots: Vec::new(),
            scope_buffer: vec![0.0; 512],
            scope_buffer_l: vec![0.0; 512],
            scope_buffer_r: vec![0.0; 512],
            spectrum_buffer: vec![0.0; 256],
            scope_write_idx: 0,
            enable_spectrum: true,
            ewma_ms_per_beat_render: 0.0,
            render_cost_warm: false,
            clock_sync: ClockSyncFilter::new(),
            audio_pll: AudioPllController::new(),
            wire_crossfade: None,
            current_serialized_wires: Vec::new(),
            interleaved_scratch: Vec::with_capacity(2048),
            rendered_frames: 0,
            engine_pass_count: 0,
            cue_solo_runtime: None,
            cue_needs_declick: false,
            retroactive_midi: crate::workspace::RetroactiveMidiCaptureBuffer::new(),
            active_modulations: Vec::new(),
            modulation_bindings: Vec::new(),
            macro_values: [0.0; 16],
            mixer_track_outputs: Vec::new(),
            retained_mixer_buffers: Vec::new(),
            metronome,
            metronome_sample_pos: 0,
            macro_bindings: HashMap::new(),
            mod_map_targets: HashMap::new(),
            mod_map_sync: HashMap::new(),
            active_span_index: ActiveSourceSpanIndex::default(),
            recorded_input_pcm: Vec::new(),
            graph_epoch: 0,
            automation_dispatch_cache: Vec::new(),
            automation_static_scratch: Vec::with_capacity(16),
            momentary_punch_in_fx: None,
            has_any_pitch_lock_node: false,
            downstream_pitch_lock_cache: HashMap::new(),
            precomputed_voice_phrases: HashMap::new(),
            voice_node_runtime_state: HashMap::new(),
            active_tuning: None,
            workspace_patch_files: alloc::collections::BTreeMap::new(),
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            patch_base_dir: None,
        }
    }

    /// Registers or updates a workspace-relative sidecar `TonaRack` patch JSON payload.
    pub fn set_workspace_patch_file(&mut self, rel_path: String, patch_json: String) {
        if tona_studio_protocol::tonarack_patch::is_safe_workspace_patch_path(&rel_path) {
            self.workspace_patch_files.insert(rel_path, patch_json);
        }
    }

    /// Resolves a `patch:` parameter string (inline `{...}` JSON or safe sidecar path) into JSON.
    #[must_use]
    pub fn resolve_patch_arg(&self, raw_patch: &str) -> Option<String> {
        crate::lens::tonarack_patch::resolve_tonarack_patch_json(
            raw_patch,
            &self.workspace_patch_files,
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            self.patch_base_dir.as_deref(),
        )
    }

    /// Returns the current transport beat position.
    #[must_use]
    pub const fn current_beat(&self) -> f64 {
        self.current_beat
    }

    /// Enables or disables the synthesized metronome click track (`M22.1`).
    pub const fn set_metronome_enabled(&mut self, enabled: bool) {
        self.metronome.set_enabled(enabled);
    }

    /// Returns `true` when the synthesized metronome click track is enabled (`M22.1`).
    #[must_use]
    pub const fn is_metronome_enabled(&self) -> bool {
        self.metronome.is_enabled()
    }

    /// Sets the independent metronome click volume in decibels (`M22.1`).
    pub fn set_metronome_volume_db(&mut self, volume_db: f32) {
        self.metronome.set_gain_db(volume_db);
    }

    /// Returns the independent metronome click volume in decibels (`M22.1`).
    #[must_use]
    pub const fn metronome_volume_db(&self) -> f32 {
        self.metronome.gain_db()
    }

    /// Appends captured stereo input PCM frames for an active take recording (`M22.1`).
    pub fn push_take_input_pcm(&mut self, samples: &[(f32, f32)]) {
        self.recorded_input_pcm.extend_from_slice(samples);
    }

    /// Clears buffered take input PCM frames (`M22.1`).
    pub fn clear_take_input_pcm(&mut self) {
        self.recorded_input_pcm.clear();
    }

    /// Drains and returns buffered take input PCM frames (`M22.1`).
    pub fn take_recorded_input_pcm(&mut self) -> Vec<(f32, f32)> {
        core::mem::take(&mut self.recorded_input_pcm)
    }

    pub fn register_sample(
        &mut self,
        name: &str,
        data: Vec<f32>,
        sample_rate: f32,
        channels: usize,
    ) {
        let sample = SampleBuffer {
            data,
            sample_rate,
            channels,
            slices: Vec::new(),
        };
        self.sample_bank.insert(name.to_lowercase(), sample.clone());
        self.pre_resolve_registered_sample(name, &sample);
        self.sync_registered_sample_to_active_graph(name, &sample);
    }

    pub const fn play(&mut self) {
        self.is_running = true;
        self.context.state.transport.playing = true;
    }

    pub const fn pause(&mut self) {
        self.is_running = false;
        self.context.state.transport.playing = false;
    }

    pub fn stop(&mut self) {
        self.is_running = false;
        self.current_beat = 0.0;
        self.rendered_frames = 0;
        self.metronome_sample_pos = 0;
        self.metronome.reset();
        self.next_event_idx = 0;
        self.pending_quantized_events = None;
        self.mpe_allocator.reset();
        self.active_glides.clear();
        for cur in self.voice_syllable_cursors.values_mut() {
            *cur = 0;
        }
        for until in self.voice_phrase_active_until_beat.values_mut() {
            *until = -1.0;
        }
        for st in self.voice_node_runtime_state.values_mut() {
            st.window_start_beat = -1.0;
            st.pending_seek_phrase_anchor = None;
        }
        if let Some(ref mut pfx) = self.momentary_punch_in_fx {
            pfx.reset();
        }
        self.sync_engine_transport();
    }

    #[must_use]
    pub const fn engine_pass_count(&self) -> u64 {
        self.engine_pass_count
    }

    pub fn process(&mut self, output_l: &mut [f32], output_r: &mut [f32]) {
        let total_frames = output_l.len().min(output_r.len());
        if total_frames == 0 {
            return;
        }

        if !self.is_running {
            output_l[..total_frames].fill(0.0);
            output_r[..total_frames].fill(0.0);
            return;
        }

        let start_beat = self.current_beat;
        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        let start_instant = std::time::Instant::now();

        let chunk_size = 256;
        let mut offset = 0;
        while offset < total_frames {
            let frames = chunk_size.min(total_frames - offset);
            self.process_slice(
                &mut output_l[offset..offset + frames],
                &mut output_r[offset..offset + frames],
            );
            offset += frames;
        }

        if let Some(ref mut pfx) = self.momentary_punch_in_fx {
            pfx.process_stereo(
                &mut output_l[..total_frames],
                &mut output_r[..total_frames],
                self.bpm,
                start_beat,
            );
        }

        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        {
            let beats_rendered = (self.current_beat - start_beat).abs();
            if beats_rendered > 1e-6 {
                if self.render_cost_warm {
                    let elapsed_ms = start_instant.elapsed().as_secs_f64() * 1000.0;
                    self.record_beat_render_cost_ms(elapsed_ms, beats_rendered);
                }
                self.render_cost_warm = true;
            }
        }
    }

    /// Renders a discrete block of `frames` and returns newly allocated left/right sample vectors.
    pub fn process_block(&mut self, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let mut out_l = vec![0.0f32; frames];
        let mut out_r = vec![0.0f32; frames];
        self.process(&mut out_l, &mut out_r);
        (out_l, out_r)
    }

    fn process_slice(&mut self, output_l: &mut [f32], output_r: &mut [f32]) {
        let frames = output_l.len().min(output_r.len());
        if frames == 0 {
            return;
        }

        self.expand_looped_audio_clip_events_if_needed();
        let mut offset = 0;
        while offset < frames {
            self.commit_pending_quantized_events_if_due(false);
            self.evaluate_automation_curves();
            let rate_ratio = self.audio_pll.rate_ratio();
            self.context.state.transport.playback_speed = rate_ratio as f32;
            let effective_bpm = self.bpm.max(20.0) * rate_ratio;
            if (effective_bpm - self.metronome.bpm()).abs() > 1e-6 {
                self.metronome.set_bpm(effective_bpm);
                self.metronome_sample_pos = beat_to_metronome_sample_pos(
                    self.current_beat,
                    self.sample_rate,
                    effective_bpm,
                );
            }
            let beats_per_sec = effective_bpm / 60.0;
            let pass_frames = self.next_control_pass_frames(frames - offset, beats_per_sec);
            let pass_end_beat =
                self.current_beat + self.frames_to_beats(pass_frames, beats_per_sec);

            self.dispatch_events(pass_end_beat, beats_per_sec, pass_frames);
            self.evaluate_active_glides(pass_frames, beats_per_sec);
            self.sync_engine_transport();
            self.render_and_output_slice(
                &mut output_l[offset..offset + pass_frames],
                &mut output_r[offset..offset + pass_frames],
                pass_frames,
            );

            self.current_beat = pass_end_beat;
            self.commit_pending_quantized_events_if_due(false);
            self.rendered_frames += pass_frames as u64;
            self.sync_engine_transport();
            self.engine_pass_count += 1;
            offset += pass_frames;
        }

        if self.enable_spectrum {
            compute_spectrum(&mut self.spectrum_buffer, output_l);
        }
    }

    fn evaluate_block_modulation_matrix(&mut self) {
        const MOD_MATRIX_LFO_RAD_PER_SEC: f64 = 0.4 * 44_100.0 / 256.0;
        let phase = (self.rendered_frames as f64 / f64::from(self.sample_rate.max(1.0)))
            * MOD_MATRIX_LFO_RAD_PER_SEC;
        let lfo_val = (phase as f32).sin();
        let count = self.modulation_bindings.len().min(16);
        let mut base_targets = [(
            audio_engine::modulation::matrix::ModTargetId {
                node_id: 0,
                param_index: 0,
            },
            0.0_f32,
        ); 16];
        for (i, b) in self.modulation_bindings.iter().take(count).enumerate() {
            base_targets[i] = (b.target, b.base_normalized);
        }
        let mut out_vals = [0.0_f32; 16];
        let mut out_telem = [audio_engine::modulation::matrix::ModArcTelemetry {
            node_id: 0,
            param_index: 0,
            base_value: 0.0,
            current_value: 0.0,
            min_bound: 0.0,
            max_bound: 0.0,
        }; 16];
        let n = self.context.state.evaluate_modulation_arcs(
            &base_targets[..count],
            &mut out_vals[..count],
            &mut out_telem[..count],
            lfo_val,
            0.0,
            &self.macro_values,
        );
        self.active_modulations.clear();
        self.active_modulations.extend_from_slice(&out_telem[..n]);
        for (b, &out_val) in self.modulation_bindings.iter().zip(out_vals.iter()).take(n) {
            let modulated_val = b.base_val + out_val * b.scale;
            if let Some(&node_id) = self.name_to_node_id.get(&b.node_name) {
                send_audio_command!(
                    self.context.command_sender(),
                    AudioCommand::UpdateParam(
                        node_id,
                        Cow::Owned(b.param_name.clone()),
                        modulated_val,
                    ),
                    "modulation_matrix_param"
                );
            }
        }
    }

    /// Renders audio through the engine graph, mixes the metronome click when enabled, and updates scope buffers.
    fn render_and_output_slice(
        &mut self,
        output_l: &mut [f32],
        output_r: &mut [f32],
        frames: usize,
    ) {
        if !self.modulation_bindings.is_empty() {
            self.evaluate_block_modulation_matrix();
        }

        let needed = frames * 2;
        if self.interleaved_scratch.len() < needed {
            self.interleaved_scratch.resize(needed, 0.0);
        }
        let interleaved = &mut self.interleaved_scratch[..needed];
        interleaved.fill(0.0);
        Self::process_slice_retaining_mixer_track_buffers(
            &mut self.context,
            interleaved,
            &mut self.retained_mixer_buffers,
        );

        for (i, [left, right]) in interleaved
            .as_chunks::<STEREO_CHANNELS>()
            .0
            .iter()
            .enumerate()
        {
            output_l[i] = *left;
            output_r[i] = *right;
        }

        if let Some(ref mut xfade) = self.wire_crossfade
            && xfade.apply_crossfade_slice(output_l, output_r)
        {
            self.wire_crossfade = None;
        }

        if self.is_running {
            if self.metronome.is_enabled() {
                self.metronome.mix_into_stereo(
                    self.metronome_sample_pos,
                    &mut output_l[..frames],
                    &mut output_r[..frames],
                );
            }
            self.metronome_sample_pos = self.metronome_sample_pos.saturating_add(frames as u64);
        }

        for i in 0..frames {
            let l = output_l[i];
            let r = output_r[i];
            let mono = f32::midpoint(l, r);
            let scope_len = self.scope_buffer.len();
            if scope_len > 0 {
                let write_slot = self.scope_write_idx % scope_len;
                self.scope_buffer[write_slot] = mono;
                if write_slot < self.scope_buffer_l.len() {
                    self.scope_buffer_l[write_slot] = l;
                }
                if write_slot < self.scope_buffer_r.len() {
                    self.scope_buffer_r[write_slot] = r;
                }
                self.scope_write_idx = self.scope_write_idx.wrapping_add(1);
            }
        }
    }

    pub fn bind_modulation_target(
        &mut self,
        arc_index: usize,
        node_name: &str,
        param_name: &str,
        base_val: f32,
        scale: f32,
    ) {
        self.modulation_bindings.push(ModulationParamBinding {
            target: audio_engine::modulation::matrix::ModTargetId {
                node_id: (arc_index as u32) + 1,
                param_index: 0,
            },
            node_name: String::from(node_name),
            param_name: String::from(param_name),
            base_normalized: 0.40,
            base_val,
            scale,
        });
    }

    pub fn inject_midi_event(&mut self, target_name: &str, event: MidiEvent) {
        let beat_ts_ms = ((self.current_beat * 60_000.0) / self.bpm.max(20.0)).round() as u64;
        self.inject_midi_event_at_ms(target_name, event, beat_ts_ms);
    }

    pub fn inject_midi_event_at_frame(&mut self, target_name: &str, event: MidiEvent, timing: u32) {
        let beat_ts_ms = ((self.current_beat * 60_000.0) / self.bpm.max(20.0)).round() as u64;
        self.inject_midi_event_at_ms_and_frame(target_name, event, beat_ts_ms, timing);
    }

    pub fn inject_midi_event_at_ms(
        &mut self,
        target_name: &str,
        event: MidiEvent,
        timestamp_ms: u64,
    ) {
        self.inject_midi_event_at_ms_and_frame(target_name, event, timestamp_ms, 0);
    }

    fn inject_midi_event_at_ms_and_frame(
        &mut self,
        target_name: &str,
        event: MidiEvent,
        timestamp_ms: u64,
        timing: u32,
    ) {
        if let MidiEvent::NoteOn { note, velocity, .. } = event {
            self.retroactive_midi
                .record_note(timestamp_ms, note, velocity);
        }
        if let Some(&node_id) = self.name_to_node_id.get(target_name) {
            let timed_event = TimedMidiEvent { timing, event };
            send_audio_command!(
                self.context.command_sender(),
                AudioCommand::InjectMidiEvent(node_id, timed_event),
                "inject_midi_event"
            );
        }
    }

    fn dispatch_macro_target_live(&mut self, binding: &MacroTargetBinding, t: f64) {
        let Some(&node_id) = self.name_to_node_id.get(&binding.target_node) else {
            return;
        };
        let interp = binding.eval_at(t);
        let empty_params = HashMap::new();
        let (canonical, node_params) = self
            .current_graph
            .as_ref()
            .and_then(|g| g.nodes.get(&binding.target_node))
            .map_or_else(
                || (String::new(), &empty_params),
                |cfg| (resolve_canonical_module(&cfg.module_type), &cfg.params),
            );

        let val_for_engine = if binding.scaling == MacroScalingKind::Decibels {
            let is_db_port = !canonical.is_empty()
                && module_registry()
                    .get_parameter_definition(&canonical, &binding.target_param)
                    .is_some_and(|def| def.unit_kind() == ParamUnit::Decibels);
            if is_db_port {
                interp
            } else {
                f64::from(db_to_linear_gain(interp as f32))
            }
        } else {
            interp
        };

        let updates = if canonical.is_empty() {
            vec![(binding.target_param.clone(), val_for_engine as f32)]
        } else {
            let effective_params = self.effective_fm_node_params(
                &binding.target_node,
                &canonical,
                &binding.target_param,
                node_params,
            );
            let translated = translate_runtime_param_updates(
                &canonical,
                effective_params.as_ref(),
                &binding.target_param,
                val_for_engine,
            );
            if translated.is_empty() {
                vec![(binding.target_param.clone(), val_for_engine as f32)]
            } else {
                translated
            }
        };

        let mut target_updates: Vec<(NodeId, String, f32)> =
            updates.into_iter().map(|(p, v)| (node_id, p, v)).collect();
        if let Some((af_id, af_updates)) = self.companion_auto_filter_updates(
            &binding.target_node,
            &binding.target_param,
            val_for_engine,
        ) {
            target_updates.extend(af_updates.into_iter().map(|(p, v)| (af_id, p, v)));
        }
        for (target_nid, resolved_param, norm_val) in target_updates {
            self.locked_param_baselines
                .insert((target_nid, resolved_param.clone()), norm_val);
            self.active_step_locks
                .remove(&(target_nid, resolved_param.clone()));
            self.send_param_update_with_mod_maps(
                target_nid,
                resolved_param,
                norm_val,
                "update_parameter_live:MacroTarget",
            );
        }
    }

    /// Dispatches [`AudioCommand::UpdateParam`] to `node_id` and synchronizes the `"center"`
    /// parameter of every upstream [`audio_engine::modules::ModMapNode`] feeding `(node_id, param)`.
    pub(crate) fn send_param_update_with_mod_maps(
        &self,
        node_id: NodeId,
        param: String,
        val: f32,
        tag: &'static str,
    ) {
        let sender = self.context.command_sender();
        let lower_param = param.to_ascii_lowercase();
        let cv_alias = crate::audio_engine_bridge::drum_params::drum_pad_cv_port_name(&lower_param)
            .filter(|alias| *alias != lower_param);
        send_audio_command!(
            sender,
            AudioCommand::UpdateParam(node_id, Cow::Owned(param), val),
            tag
        );
        for key in [Some((node_id, lower_param)), cv_alias.map(|a| (node_id, a))]
            .into_iter()
            .flatten()
        {
            if let Some(mm_ids) = self.mod_map_targets.get(&key) {
                for &mm_id in mm_ids {
                    let next_center = self.mod_map_sync.get(&mm_id).map_or(val, |sync| {
                        (val + sync.offset).clamp(sync.lower, sync.upper)
                    });
                    send_audio_command!(
                        sender,
                        AudioCommand::UpdateParam(
                            mm_id,
                            Cow::Borrowed(audio_engine::modules::mod_map::PARAM_CENTER),
                            next_center,
                        ),
                        tag
                    );
                }
            }
        }
    }

    fn flush_pending_live_commands(&mut self) {
        let cmd_rx = self.context.command_sender().receiver();
        let prev_rt = self.context.state.realtime_safety_checks;
        self.context.state.realtime_safety_checks = false;
        self.context.state.process_incoming_commands(&cmd_rx);
        self.context.state.realtime_safety_checks = prev_rt;
    }

    /// Updates a parameter or performance `macro` live in real time without recompiling (`M22.1`).
    pub fn update_parameter_live(&mut self, target_name: &str, param_name: &str, value: f32) {
        if !value.is_finite() {
            return;
        }
        if matches!(
            target_name.to_ascii_lowercase().as_str(),
            "master" | "out" | "metronome"
        ) {
            if param_name.eq_ignore_ascii_case("metronome_enabled") {
                self.set_metronome_enabled(value >= 0.5);
                return;
            }
            if param_name.eq_ignore_ascii_case("metronome_volume_db") {
                self.set_metronome_volume_db(value);
                return;
            }
        }

        let matched_macro = if self.macro_bindings.contains_key(target_name) {
            Some(target_name.to_string())
        } else if matches!(target_name, "macro" | "global")
            && self.macro_bindings.contains_key(param_name)
        {
            Some(param_name.to_string())
        } else {
            None
        };

        if let Some(macro_name) = matched_macro {
            let t = f64::from(value.clamp(0.0, 1.0));
            if let Some(bindings) = self.macro_bindings.get(&macro_name).cloned() {
                for binding in &bindings {
                    self.dispatch_macro_target_live(binding, t);
                }
                self.flush_pending_live_commands();
            }
            return;
        }

        let (resolved_node_name, raw_effective_param, is_bpm) = self
            .current_graph
            .as_ref()
            .and_then(|g| g.resolve_query_target(target_name, param_name))
            .map_or_else(
                || (target_name.to_string(), param_name.to_string(), false),
                |(node_name, _canon, raw_param, bpm)| (node_name, raw_param, bpm),
            );
        let effective_param = if raw_effective_param.trim().eq_ignore_ascii_case("drv") {
            crate::evaluator::constants::PARAM_DRIVE.to_string()
        } else {
            raw_effective_param
        };

        if is_bpm {
            if value > 1.0 {
                self.bpm = f64::from(value);
                self.sync_engine_transport();
            }
            return;
        }

        let node_id_opt = self
            .name_to_node_id
            .get(&resolved_node_name)
            .copied()
            .or_else(|| {
                self.name_to_node_id
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&resolved_node_name))
                    .map(|(_, &id)| id)
            });

        if let Some(node_id) = node_id_opt {
            self.apply_live_node_param_update(node_id, &resolved_node_name, effective_param, value);
        }
    }

    fn supersede_active_live_automations(&mut self, resolved_node_name: &str, param_name: &str) {
        const LIVE_OVERRIDE_BEAT_EPS: f64 = 1.0e-9;
        if !self.is_running {
            return;
        }
        let canon_param =
            crate::evaluator::expressions::song_param_query::canonical_param_name(param_name)
                .into_owned();
        let companion_id = self
            .current_graph
            .as_ref()
            .and_then(|g| g.companion_filter_counterpart(resolved_node_name, &canon_param, false));
        let cur_beat = self.current_beat;
        let matches_target = |tid: &str| {
            tid.eq_ignore_ascii_case(resolved_node_name)
                || companion_id
                    .as_deref()
                    .is_some_and(|cid| tid.eq_ignore_ascii_case(cid))
        };
        for auto in &mut self.automations {
            let auto_canon = crate::evaluator::expressions::song_param_query::canonical_param_name(
                &auto.parameter,
            );
            if matches_target(&auto.target_id)
                && auto_canon.eq_ignore_ascii_case(&canon_param)
                && auto.drives_at(cur_beat)
            {
                auto.superseded_at_beat = auto.superseded_at_beat.min(cur_beat);
            }
        }
        let next_idx = self.next_event_idx;
        let mut idx = 0_usize;
        self.sorted_events.retain(|ev| {
            let cur = idx;
            idx += 1;
            if cur < next_idx || ev.event_type != crate::types::constants::EVENT_AUTOMATE {
                return true;
            }
            let start_b = ev
                .params
                .get(crate::types::constants::PARAM_START_BEAT)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(ev.time_in_beats);
            if start_b > cur_beat + LIVE_OVERRIDE_BEAT_EPS || !matches_target(&ev.target_id) {
                return true;
            }
            let ev_param = ev
                .params
                .get(crate::types::constants::PARAM_PARAMETER)
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            !crate::evaluator::expressions::song_param_query::canonical_param_name(ev_param)
                .eq_ignore_ascii_case(&canon_param)
        });
    }

    fn apply_live_node_param_update(
        &mut self,
        node_id: NodeId,
        resolved_node_name: &str,
        effective_param: String,
        value: f32,
    ) {
        self.supersede_active_live_automations(resolved_node_name, &effective_param);
        let empty_params = HashMap::new();
        let (canonical_mod, node_params) = self
            .current_graph
            .as_ref()
            .and_then(|g| {
                g.nodes.get(resolved_node_name).or_else(|| {
                    g.nodes
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(resolved_node_name))
                        .map(|(_, v)| v)
                })
            })
            .map_or_else(
                || (String::new(), &empty_params),
                |cfg| (resolve_canonical_module(&cfg.module_type), &cfg.params),
            );

        let companion = self.companion_auto_filter_updates(
            resolved_node_name,
            &effective_param,
            f64::from(value),
        );
        let updates = if canonical_mod.is_empty() {
            vec![(effective_param, value)]
        } else {
            let effective_params = self.effective_fm_node_params(
                resolved_node_name,
                &canonical_mod,
                &effective_param,
                node_params,
            );
            let translated = translate_runtime_param_updates(
                &canonical_mod,
                effective_params.as_ref(),
                &effective_param,
                f64::from(value),
            );
            if translated.is_empty() {
                let fallback = crate::audio_engine_bridge::resolve_automatable_parameter(
                    &canonical_mod,
                    &effective_param,
                )
                .unwrap_or_else(|| {
                    crate::audio_engine_bridge::resolve_parameter_name(
                        &canonical_mod,
                        &effective_param,
                    )
                });
                vec![(fallback, value)]
            } else {
                translated
            }
        };

        let mut target_updates: Vec<(NodeId, String, f32)> =
            updates.into_iter().map(|(p, v)| (node_id, p, v)).collect();
        if let Some((af_id, af_updates)) = companion {
            target_updates.extend(af_updates.into_iter().map(|(p, v)| (af_id, p, v)));
        }
        for (target_nid, resolved_param, norm_val) in target_updates {
            self.locked_param_baselines
                .insert((target_nid, resolved_param.clone()), norm_val);
            self.active_step_locks
                .remove(&(target_nid, resolved_param.clone()));
            self.send_param_update_with_mod_maps(
                target_nid,
                resolved_param,
                norm_val,
                "update_parameter_live",
            );
        }
        self.flush_pending_live_commands();
    }
}
