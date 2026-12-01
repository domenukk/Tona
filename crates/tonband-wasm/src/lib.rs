//! WebAssembly SDK for the `tonband` modular synthesizer graph ([`WasmModularGraph`]) and the
//! `Tona` live and adaptive music runtime ([`WasmAudioRuntime`]).
//!
//! Runs identically in Node.js, Web Workers, and browser `AudioWorkletProcessor` contexts with
//! zero-allocation planar linear-memory views, editor validation/formatting/completion helpers,
//! and lossless FLAC / 16-bit WAV encoders.

pub mod browser_preview;
pub mod constants;
pub mod engine_embed;
pub mod error;
mod flac_codec;
mod mix_and_metronome;
mod mixer_dsp_ext;
mod node_lookup;
mod param_intern;
pub mod precompiled_graph;
mod precomputed_lookup;
mod punch_in_master_fx;
mod runtime_audition;
pub mod runtime_introspection;
mod runtime_render;
pub mod script_tools;
mod telemetry_binary;
pub mod telemetry_ext;

use audio_engine::commands::AudioCommand;
pub use constants::{MAX_WORKLET_PLANAR_FRAMES, STOP_DECLICK_SAMPLES, VALID_FLAC_BIT_DEPTHS};
pub use engine_embed::{
    WasmAudioEngine, WasmCompileValidationReport, WasmCompletionItem, WasmDiagnosticItem,
    WasmModularGraph, WasmModuleDescriptor, WasmModuleSummary, WasmParameterDescriptor,
    WasmPortDescriptor, format_tona_script_fix_wasm, format_tona_script_wasm,
    get_tona_script_completions, get_tona_script_completions_json, list_available_modules_json,
    module_descriptor_json, render_tona_script_offline_flac_wasm,
    render_tona_script_offline_wav16_wasm, render_tona_seamless_loop_wav16_wasm,
    scrub_tona_value_in_source_wasm, try_get_tona_script_completions_json,
    try_render_tona_script_offline_flac, try_render_tona_script_offline_wav16,
    try_scrub_tona_value_in_source, try_validate_tona_script_json, validate_tona_script,
    validate_tona_script_json,
};
pub use error::TonbandWasmError;
pub(crate) use flac_codec::to_int;
pub use flac_codec::{encode_flac, encode_pcm_to_flac_wasm, try_encode_flac, wasm_linear_memory};
pub use node_lookup::{
    compute_peaks_csv_wasm, encode_pcm_to_wav16_wasm, parse_note_name_to_midi,
    parse_punch_in_fx_slug, try_parse_punch_in_fx_slug,
};
pub use precompiled_graph::{
    PRECOMPILED_SCRIPT_SCHEMA_VERSION, PrecompiledScriptPayload, compile_script_graph,
    compile_script_graph_json, decode_precompiled_script_json, try_compile_script_graph,
    try_compile_script_graph_json, validate_precompiled_payload,
};
use precomputed_lookup::{PrecomputedRuntimeLookup, RegisteredSampleSlot};
pub use runtime_introspection::{
    WasmMacroScaling, WasmMacroSummary, WasmMacroTargetSummary, WasmSectionSummary,
    WasmTrackSummary,
};
use runtime_render::{PendingNoteOff, PrecomputedSpanClip, StopDeclickState};
use serde::{Deserialize, Serialize};
pub use telemetry_ext::BINARY_TELEMETRY_F32_LEN;
use tonalang::runtime::AudioRuntime;
use wasm_bindgen::prelude::*;

use self::constants::{
    DEFAULT_BPM, DEFAULT_CALIBRATION_FREQ_HZ, DEFAULT_CALIBRATION_GAIN, FALLBACK_LOOP_LENGTH_BEATS,
    LOOP_ENABLED_MAX_BEATS, MAX_ACTIVE_SLICE_VOICES, MAX_BPM, MAX_SAMPLE_RATE_HZ,
    MAX_SET_LOOP_BEATS, MAX_WARM_PREROLL_BEATS, MIN_BPM, MIN_SAMPLE_RATE_HZ, MIN_SET_LOOP_BEATS,
    NO_PENDING_BAR_SWAP_BEAT, PENDING_NOTE_OFFS_CAPACITY, REWIND_BEAT_RESET_EPS,
    SEEK_NOOP_EPSILON_BEATS, SPECTRUM_FFT_SCRATCH_LEN, STEREO_CHANNEL_COUNT,
    STOP_DECLICK_ACTIVE_EPS, TELEMETRY_JSON_INITIAL_CAPACITY,
};

/// Canonical alias for the browser `AudioWorkletProcessor` runtime engine.
pub type WasmAudioWorkletEngine = WasmAudioRuntime;

const DEFAULT_FALLBACK_SAMPLE_RATE_HZ: f32 = 48_000.0;
const FNV1A_64_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_64_PRIME: u64 = 0x0100_0000_01b3;

#[derive(Debug, Clone)]
pub(crate) struct SharedSampleBufferEntry {
    pub canonical_key: String,
    pub pcm: std::sync::Arc<Vec<f32>>,
    pub sample_rate: f32,
    pub channels: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct SharedAliasSlot {
    pub key: String,
    pub basename: String,
    pub shared_idx: usize,
}

fn compute_pcm_content_hash(pcm: &[f32], sample_rate: f32, channels: usize) -> u64 {
    let mut hash = FNV1A_64_OFFSET;
    let mix_u64 = |state: &mut u64, word: u64| {
        for b in word.to_le_bytes() {
            *state ^= u64::from(b);
            *state = state.wrapping_mul(FNV1A_64_PRIME);
        }
    };
    mix_u64(&mut hash, channels as u64);
    mix_u64(&mut hash, u64::from(sample_rate.to_bits()));
    mix_u64(&mut hash, pcm.len() as u64);
    for &sample in pcm {
        for b in sample.to_bits().to_le_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(FNV1A_64_PRIME);
        }
    }
    hash
}

fn push_unique_alias(out: &mut Vec<String>, raw: &str) {
    let lower = raw.trim().to_ascii_lowercase();
    if !lower.is_empty() && !out.contains(&lower) {
        out.push(lower);
    }
}

fn expand_canonical_sample_aliases(primary_name: &str, aliases_newline: &str) -> Vec<String> {
    let mut out = Vec::new();
    push_unique_alias(&mut out, primary_name);
    for line in aliases_newline.lines() {
        push_unique_alias(&mut out, line);
    }
    let seeds = out.clone();
    for seed in seeds {
        let stripped = seed.strip_prefix('@').unwrap_or(seed.as_str());
        let base = stripped.rsplit('/').next().unwrap_or(stripped);
        if !base.is_empty() {
            push_unique_alias(&mut out, base);
            push_unique_alias(&mut out, &format!("audio/{base}"));
            push_unique_alias(&mut out, &format!("samples/{base}"));
            push_unique_alias(&mut out, &format!("@samples/{base}"));
            if let Some((stem, _ext)) = base.rsplit_once('.')
                && !stem.is_empty()
            {
                push_unique_alias(&mut out, stem);
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StepScheduleHeaderDto {
    bpm: Option<f64>,
    total_beats: Option<f64>,
}

/// Summary returned when a `Tona` source is compiled and loaded into [`WasmAudioRuntime`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmScriptLoadSummary {
    /// Whether the script compiled without fatal errors and was loaded into the runtime.
    pub ok: bool,
    /// Active tempo in beats per minute.
    pub bpm: f64,
    /// Active loop region start beat.
    pub loop_start_beat: f64,
    /// Active loop region length in beats.
    pub loop_length_beats: f64,
    /// Whether loop region wrapping is enabled.
    pub loop_enabled: bool,
    /// Number of active DSP graph nodes.
    pub node_count: usize,
    /// Number of scheduled musical and automation events.
    pub event_count: usize,
    /// Compiler diagnostic messages (warnings or errors).
    pub diagnostics: Vec<String>,
}

/// Real-time `Tona` music runtime for zero-allocation execution inside browser
/// `AudioWorkletProcessor` callbacks, Web Workers, games, and Node.js applications.
#[wasm_bindgen]
pub struct WasmAudioRuntime {
    pub(crate) runtime: AudioRuntime,
    pub(crate) sample_rate: f32,
    pub(crate) loop_start_beat: f64,
    pub(crate) loop_length_beats: f64,
    pub(crate) loop_enabled: bool,
    pub(crate) last_left: Vec<f32>,
    pub(crate) last_right: Vec<f32>,
    pub(crate) planar_left_buf: Vec<f32>,
    pub(crate) planar_right_buf: Vec<f32>,
    pub(crate) telemetry_f32_buf: Vec<f32>,
    pub(crate) spectrum_scratch: Vec<f32>,
    pub(crate) pending_note_offs: Vec<PendingNoteOff>,
    last_schedule_json: String,
    pub(crate) last_loaded_script: String,
    pub(crate) last_load_summary_json: String,
    last_error: String,
    pub(crate) audition_frames_remaining: usize,
    pub(crate) active_slice_voices: Vec<node_lookup::AuditionSliceVoice>,
    pub(crate) browser_preview: browser_preview::BrowserPreviewEngine,
    telemetry_json_buf: Vec<u8>,
    pub(crate) seek_xfade_l: Vec<f32>,
    pub(crate) seek_xfade_r: Vec<f32>,
    pub(crate) seek_xfade_pos: usize,
    pub(crate) seek_xfade_total: usize,
    pub(crate) stop_declick: StopDeclickState,
    pub(crate) lookup: PrecomputedRuntimeLookup,
    pub(crate) registered_samples: Vec<RegisteredSampleSlot>,
    pub(crate) shared_sample_buffers: Vec<(u64, SharedSampleBufferEntry)>,
    pub(crate) alias_sample_slots: Vec<SharedAliasSlot>,
    pub(crate) sample_alias_arcs:
        std::collections::HashMap<String, (std::sync::Arc<Vec<f32>>, f32, usize)>,
    pub(crate) spanning_clips: Vec<PrecomputedSpanClip>,
    pub(crate) punch_in_active: bool,
    pub(crate) calibration_tone_enabled: bool,
    pub(crate) calibration_tone_freq_hz: f32,
    pub(crate) calibration_tone_gain: f32,
    pub(crate) calibration_tone_phase: f64,
    pub(crate) telemetry_ext: telemetry_ext::TelemetryExtState,
    pub(crate) session_launcher: tonalang::runtime::live_control::LiveSessionLauncher,
    pub(crate) session_spans_drained: bool,
    pub(crate) master_punch_in_fx: tonalang::runtime::live_control::MasterPunchInFxProcessor,
    pub(crate) section_morph: punch_in_master_fx::WebSectionMorphState,
}

impl std::fmt::Debug for WasmAudioRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WasmAudioRuntime")
            .field("sample_rate", &self.sample_rate)
            .field("current_beat", &self.runtime.current_beat)
            .field("loop_start_beat", &self.loop_start_beat)
            .field("loop_length_beats", &self.loop_length_beats)
            .field("loop_enabled", &self.loop_enabled)
            .field("bpm", &self.runtime.bpm)
            .field("is_running", &self.runtime.is_running)
            .finish_non_exhaustive()
    }
}

#[wasm_bindgen]
impl WasmAudioRuntime {
    /// Creates a new `WasmAudioRuntime` at `sample_rate` Hz (clamped to `8000.0..=192000.0`) with
    /// pre-allocated planar audio buffers, 768-float binary telemetry, and interned parameter names.
    #[must_use]
    #[wasm_bindgen(constructor)]
    pub fn new(sample_rate: f32) -> Self {
        let _interned = param_intern::ensure_param_intern_table();
        let clamped_sr = if sample_rate.is_finite() {
            sample_rate.clamp(MIN_SAMPLE_RATE_HZ, MAX_SAMPLE_RATE_HZ)
        } else {
            DEFAULT_FALLBACK_SAMPLE_RATE_HZ
        };
        let min_wire_xfade =
            tonalang::runtime::wire_crossfade::WireCrossfadeRamp::frames_for_sample_rate(
                f64::from(clamped_sr),
            );
        let xfade_frames = ((clamped_sr * 0.005).round() as usize)
            .max(min_wire_xfade)
            .clamp(96, 256.min(runtime_render::MAX_HOT_SWAP_XFADE_FRAMES));
        let mut runtime = AudioRuntime::new(clamped_sr);
        runtime.play();
        Self {
            runtime,
            sample_rate: clamped_sr,
            loop_start_beat: 0.0,
            loop_length_beats: 0.0,
            loop_enabled: true,
            last_left: Vec::with_capacity(MAX_WORKLET_PLANAR_FRAMES),
            last_right: Vec::with_capacity(MAX_WORKLET_PLANAR_FRAMES),
            planar_left_buf: vec![0.0_f32; MAX_WORKLET_PLANAR_FRAMES],
            planar_right_buf: vec![0.0_f32; MAX_WORKLET_PLANAR_FRAMES],
            telemetry_f32_buf: vec![0.0_f32; BINARY_TELEMETRY_F32_LEN],
            spectrum_scratch: vec![0.0_f32; SPECTRUM_FFT_SCRATCH_LEN],
            pending_note_offs: Vec::with_capacity(PENDING_NOTE_OFFS_CAPACITY),
            last_schedule_json: String::new(),
            last_loaded_script: String::new(),
            last_load_summary_json: String::new(),
            last_error: String::new(),
            audition_frames_remaining: 0,
            active_slice_voices: Vec::with_capacity(MAX_ACTIVE_SLICE_VOICES),
            browser_preview: browser_preview::BrowserPreviewEngine::new(clamped_sr),
            telemetry_json_buf: Vec::with_capacity(TELEMETRY_JSON_INITIAL_CAPACITY),
            seek_xfade_l: vec![0.0_f32; xfade_frames],
            seek_xfade_r: vec![0.0_f32; xfade_frames],
            seek_xfade_pos: xfade_frames,
            seek_xfade_total: xfade_frames,
            stop_declick: StopDeclickState::new(clamped_sr),
            lookup: PrecomputedRuntimeLookup::default(),
            registered_samples: Vec::new(),
            shared_sample_buffers: Vec::new(),
            alias_sample_slots: Vec::new(),
            sample_alias_arcs: std::collections::HashMap::new(),
            spanning_clips: Vec::new(),
            punch_in_active: false,
            calibration_tone_enabled: false,
            calibration_tone_freq_hz: DEFAULT_CALIBRATION_FREQ_HZ,
            calibration_tone_gain: DEFAULT_CALIBRATION_GAIN,
            calibration_tone_phase: 0.0,
            telemetry_ext: telemetry_ext::TelemetryExtState::new(clamped_sr),
            session_launcher: tonalang::runtime::live_control::LiveSessionLauncher::new(),
            session_spans_drained: false,
            master_punch_in_fx: tonalang::runtime::live_control::MasterPunchInFxProcessor::new(
                clamped_sr,
            ),
            section_morph: punch_in_master_fx::WebSectionMorphState::new(clamped_sr),
        }
    }

    /// Compiles `source` (`Tona` `.tona` code) and hot-reloads the runtime at the next bar
    /// boundary when playing past beat `0.0` (or immediately when stopped), returning a JSON
    /// summary `{ ok, bpm, loop_start_beat, loop_length_beats, loop_enabled, node_count, event_count, diagnostics }`.
    ///
    /// On compile error, keeps the previously loaded graph playing uninterrupted.
    ///
    /// # Errors
    ///
    /// Returns an error string if the script fails to compile or if JSON serialization fails.
    pub fn load_script(&mut self, source: &str) -> Result<String, String> {
        let quantize_bars = self.resolve_auto_quantize_bars();
        self.load_script_quantized(source, quantize_bars)
    }

    /// Compiles `source` (`Tona` `.tona` code) and hot-reloads the runtime quantized to
    /// `quantize_bars` bars (`0.0` for immediate takeover, `1.0` for next-bar takeover), returning
    /// a JSON summary `{ ok, bpm, loop_start_beat, loop_length_beats, loop_enabled, node_count, event_count, diagnostics }`.
    ///
    /// On compile error, keeps the previously loaded graph playing uninterrupted.
    ///
    /// # Errors
    ///
    /// Returns an error string if the script fails to compile or if JSON serialization fails.
    pub fn load_script_quantized(
        &mut self,
        source: &str,
        quantize_bars: f64,
    ) -> Result<String, String> {
        if self.is_duplicate_loaded_script(source) {
            return Ok(self.last_load_summary_json.clone());
        }
        let payload = compile_script_graph(source)?;
        self.install_compiled_graph(payload.graph, payload.diagnostics, source, quantize_bars)
    }

    /// Installs a precompiled [`PrecompiledScriptPayload`] JSON without running `tonalang::compile` on
    /// the audio thread, auto-quantizing to `1.0` bar when playing past beat `0.0` (else `0.0`).
    ///
    /// Rejects malformed JSON, unsupported `schema_version`, or invalid bounds while keeping the
    /// active graph playing uninterrupted.
    ///
    /// # Errors
    ///
    /// Returns an error string if `graph_json` fails deserialization/validation or summary encoding fails.
    pub fn load_compiled_graph(
        &mut self,
        graph_json: &str,
        source: &str,
    ) -> Result<String, String> {
        let quantize_bars = self.resolve_auto_quantize_bars();
        self.load_compiled_graph_quantized(graph_json, source, quantize_bars)
    }

    /// Installs a precompiled [`PrecompiledScriptPayload`] JSON quantized to `quantize_bars` bars
    /// without invoking `tonalang::compile` on the `AudioWorklet` thread.
    ///
    /// Rejects malformed JSON, unsupported `schema_version`, or invalid bounds while keeping the
    /// active graph playing uninterrupted.
    ///
    /// # Errors
    ///
    /// Returns an error string if `graph_json` fails deserialization/validation or summary encoding fails.
    pub fn load_compiled_graph_quantized(
        &mut self,
        graph_json: &str,
        source: &str,
        quantize_bars: f64,
    ) -> Result<String, String> {
        self.load_compiled_graph_quantized_internal(graph_json, source, quantize_bars)
    }

    /// Returns the beat at which a pending quantized script reload will take over,
    /// or `-1.0` when no quantized swap is queued.
    #[must_use]
    pub fn pending_bar_swap_beat(&self) -> f64 {
        self.runtime
            .pending_quantized_events
            .as_ref()
            .map_or(NO_PENDING_BAR_SWAP_BEAT, |(swap_beat, _, _)| *swap_beat)
    }

    /// Applies a JSON schedule header (`{ bpm?, totalBeats? }`), updating tempo and fallback loop
    /// length and initializing the default graph if none is loaded.
    pub fn set_schedule(&mut self, schedule_json: &str) -> bool {
        if !schedule_json.is_empty() && self.last_schedule_json == schedule_json {
            return true;
        }
        let parsed: StepScheduleHeaderDto = match serde_json::from_str(schedule_json) {
            Ok(val) => val,
            Err(err) => {
                self.last_error = format!("set_schedule invalid JSON: {err}");
                return false;
            }
        };
        self.ensure_default_graph();
        self.last_error.clear();
        self.last_schedule_json.clear();
        self.last_schedule_json.push_str(schedule_json);
        if let Some(bpm) = parsed.bpm {
            self.set_bpm(bpm);
        }
        let has_script_events = self
            .runtime
            .current_graph
            .as_ref()
            .is_some_and(|g| !g.events.is_empty());
        if !has_script_events && let Some(total_beats) = parsed.total_beats {
            self.set_loop(0.0, total_beats);
        }
        true
    }

    /// Returns the most recent schedule error message, or `""` when no error occurred.
    #[must_use]
    pub fn last_error(&self) -> String {
        self.last_error.clone()
    }

    /// Starts (`true`) or pauses (`false`) real-time transport playback.
    ///
    /// Pausing while active audio is playing arms a ~`2 ms` (`96` samples @ `48 kHz`) smooth cosine
    /// de-click ramp rendered with zero heap allocations on the next audio block, followed by
    /// `CC 123` All-Notes-Off across all 16 MIDI channels and `GraphMessage::HardStop` on samplers.
    pub fn set_playing(&mut self, playing: bool) {
        if playing {
            self.stop_declick.cancel();
            if !self.runtime.is_running
                && (self.current_beat() <= REWIND_BEAT_RESET_EPS
                    || self.runtime.current_beat <= REWIND_BEAT_RESET_EPS)
            {
                self.reset_loudness_meter();
            }
            self.runtime.play();
        } else {
            let was_running = self.runtime.is_running;
            let has_active_audio = was_running
                && self.runtime.current_graph.is_some()
                && self
                    .last_left
                    .iter()
                    .chain(&self.last_right)
                    .any(|&s| s.abs() > STOP_DECLICK_ACTIVE_EPS);
            self.runtime.pause();
            self.last_left.clear();
            self.last_right.clear();
            if has_active_audio {
                self.stop_declick.arm();
            } else {
                self.stop_declick.cancel();
                if was_running && self.runtime.current_graph.is_some() {
                    self.silence_all_nodes_in_place();
                    self.pending_note_offs.clear();
                }
            }
        }
    }

    /// Updates transport tempo in beats per minute (`20.0..=300.0`) with zero heap allocations.
    /// Non-finite inputs (`NaN`, `±Infinity`) are ignored, preserving the current tempo.
    pub fn set_bpm(&mut self, bpm: f64) {
        if !bpm.is_finite() {
            return;
        }
        let clamped = bpm.clamp(MIN_BPM, MAX_BPM);
        self.runtime.bpm = clamped;
        if let Some(ref mut graph) = self.runtime.current_graph {
            graph.bpm = clamped;
        }
        self.runtime
            .context
            .state
            .handle_command(AudioCommand::SetTransportTempo(clamped as f32));
    }

    /// Sets the active transport loop window `[start_beat, start_beat + length_beats)` in beats.
    pub fn set_loop(&mut self, start_beat: f64, length_beats: f64) {
        let clamped_start = if start_beat.is_finite() {
            start_beat.max(0.0)
        } else {
            0.0
        };
        let clamped_len = if length_beats.is_finite() {
            length_beats.clamp(MIN_SET_LOOP_BEATS, MAX_SET_LOOP_BEATS)
        } else {
            FALLBACK_LOOP_LENGTH_BEATS
        };
        let enabled = clamped_len < LOOP_ENABLED_MAX_BEATS;
        self.loop_enabled = enabled;
        self.loop_start_beat = clamped_start;
        if enabled {
            self.loop_length_beats = clamped_len;
        }
        if let Some(ref mut graph) = self.runtime.current_graph {
            graph.loop_enabled = enabled;
            if enabled {
                graph.loop_length_beats = clamped_start + clamped_len;
                graph.loop_region_beats = Some((clamped_start, clamped_start + clamped_len));
            }
        }
        if enabled {
            self.wrap_playhead_to_loop_region();
        }
    }

    /// Enables or disables transport loop wrapping while preserving configured loop bounds.
    pub fn set_loop_enabled(&mut self, enabled: bool) {
        self.loop_enabled = enabled;
        if let Some(ref mut graph) = self.runtime.current_graph {
            graph.loop_enabled = enabled;
        }
        if enabled {
            self.wrap_playhead_to_loop_region();
        }
    }

    /// Returns `true` when transport loop wrapping is currently enabled.
    #[must_use]
    pub fn loop_enabled(&self) -> bool {
        self.loop_enabled
            && self
                .runtime
                .current_graph
                .as_ref()
                .is_none_or(|g| g.loop_enabled)
    }

    /// Seeks the playhead to `target_beat` with click-free equal-power crossfading during live
    /// playback (or up to `pre_roll_beats` of warm pre-roll while paused) and zero live allocations.
    pub fn seek_to_beat_warm(&mut self, target_beat: f64, pre_roll_beats: f64) {
        let clamped_target = if target_beat.is_finite() {
            target_beat.max(0.0)
        } else {
            0.0
        };
        let clamped_pre_roll = if pre_roll_beats.is_finite() {
            pre_roll_beats.clamp(0.0, MAX_WARM_PREROLL_BEATS)
        } else {
            0.0
        };
        if clamped_target <= REWIND_BEAT_RESET_EPS {
            self.reset_loudness_meter();
        }
        if (self.runtime.current_beat - clamped_target).abs() < SEEK_NOOP_EPSILON_BEATS {
            return;
        }
        if self.runtime.is_running && self.runtime.current_graph.is_some() {
            let xfade_frames = self.seek_xfade_l.len().min(self.seek_xfade_r.len());
            if xfade_frames > 0 {
                self.seek_xfade_l[..xfade_frames].fill(0.0);
                self.seek_xfade_r[..xfade_frames].fill(0.0);
                let prev_spec = self.runtime.enable_spectrum;
                self.runtime.enable_spectrum = false;
                self.runtime.process(
                    &mut self.seek_xfade_l[..xfade_frames],
                    &mut self.seek_xfade_r[..xfade_frames],
                );
                self.runtime.enable_spectrum = prev_spec;
                self.seek_xfade_pos = 0;
                self.seek_xfade_total = xfade_frames;
            }
            self.seek_live_in_place(clamped_target);
        } else {
            self.seek_xfade_pos = self.seek_xfade_total;
            self.runtime
                .seek_to_beat_warm(clamped_target, clamped_pre_roll);
        }
        self.wrap_playhead_to_loop_region();
    }

    /// Updates a live track/node parameter (such as `"cutoff"`, `"gain_db"`, `"pan"`, `"muted"`,
    /// `"bypass"`) or performance `macro` in place with zero heap allocations.
    pub fn set_node_parameter(&mut self, node_name: &str, param_name: &str, value: f32) -> bool {
        self.set_node_parameter_internal(node_name, param_name, value)
    }

    /// Enables or disables solo on `track_name`, muting non-soloed tracks while preserving return buses.
    pub fn set_track_solo(&mut self, track_name: &str, solo: bool) -> bool {
        self.set_track_solo_internal(track_name, solo)
    }

    /// Clears all session-local track solo states with zero heap allocations (e.g. on project switch).
    pub fn clear_solo_states(&mut self) {
        self.clear_solo_states_internal();
    }

    /// Enables or disables the metronome click track and sets its gain in dB (`-60.0..=12.0`).
    pub fn set_metronome(&mut self, enabled: bool, volume_db: f32) {
        self.set_metronome_internal(enabled, volume_db);
    }

    /// Enables or disables a sine calibration test tone at `frequency_hz` (`20..=20000` Hz) and
    /// `level_db` (`-60.0..=6.0` dBFS).
    pub fn set_calibration_test_tone(&mut self, enabled: bool, frequency_hz: f32, level_db: f32) {
        self.set_calibration_test_tone_internal(enabled, frequency_hz, level_db);
    }

    /// Returns the current transport playhead position in beats, preserving pre-loop play-in and
    /// wrapping positions past `loop_end` when loop mode is enabled.
    #[must_use]
    pub fn current_beat(&self) -> f64 {
        let beat = if self.runtime.current_beat.is_finite() {
            self.runtime.current_beat.max(0.0)
        } else {
            0.0
        };
        if !self.loop_enabled {
            return beat;
        }
        let (start, len) = if self.loop_length_beats > 0.0 {
            (self.loop_start_beat, self.loop_length_beats)
        } else {
            let graph_len = self
                .runtime
                .current_graph
                .as_ref()
                .map_or(0.0, |g| g.loop_length_beats);
            (0.0, graph_len)
        };
        if len > 0.0 && beat >= start + len {
            start + (beat - start).rem_euclid(len)
        } else {
            beat
        }
    }

    /// Returns the active transport tempo in beats per minute.
    #[must_use]
    pub fn bpm(&self) -> f64 {
        let base_bpm = if self.runtime.bpm.is_finite() && self.runtime.bpm > 0.0 {
            self.runtime.bpm
        } else {
            self.runtime
                .current_graph
                .as_ref()
                .map(|g| g.bpm)
                .filter(|b| b.is_finite() && *b > 0.0)
                .unwrap_or(DEFAULT_BPM)
        };
        base_bpm.max(1.0)
    }

    /// Triggers (`active = true`) or releases (`active = false`) a momentary punch-in master FX
    /// (for example `"dj_filter_lp"`, `"tape_stop"`, `"stutter16"`, `"freeze"`) at `intensity`
    /// (`0.0..=1.0`) with zero heap allocations.
    ///
    /// # Errors
    ///
    /// Returns an error string if `fx_slug` is not a recognized punch-in effect identifier.
    pub fn trigger_punch_in_fx(
        &mut self,
        fx_slug: &str,
        active: bool,
        intensity: f32,
    ) -> Result<(), String> {
        let fx = parse_punch_in_fx_slug(fx_slug)?;
        self.set_punch_in_pad_in_place(fx, active, intensity);
        Ok(())
    }

    /// Renders `Math.min(left_out.length, right_out.length)` stereo frames directly into
    /// caller-provided planar `Float32Array` slices.
    pub fn render_planar_block(&mut self, left_out: &mut [f32], right_out: &mut [f32]) -> usize {
        let frames = left_out.len().min(right_out.len());
        let rendered = self.render_planar_into(&mut left_out[..frames], &mut right_out[..frames]);
        if rendered > 0 {
            self.feed_telemetry_block(&mut left_out[..rendered], &mut right_out[..rendered]);
            self.last_left.clear();
            self.last_left.extend_from_slice(&left_out[..rendered]);
            self.last_right.clear();
            self.last_right.extend_from_slice(&right_out[..rendered]);
        }
        rendered
    }

    /// Renders up to `max_planar_frames()` (`4096`) stereo frames into pre-allocated WASM linear
    /// memory (`planar_left_ptr` / `planar_right_ptr`) with zero heap allocations and zero copies.
    pub fn render_planar_in_place(&mut self, frames: usize) -> usize {
        let count = frames.min(MAX_WORKLET_PLANAR_FRAMES);
        let mut left_buf = core::mem::take(&mut self.planar_left_buf);
        let mut right_buf = core::mem::take(&mut self.planar_right_buf);
        let rendered = self.render_planar_into(&mut left_buf[..count], &mut right_buf[..count]);
        if rendered > 0 {
            self.feed_telemetry_block(&mut left_buf[..rendered], &mut right_buf[..rendered]);
            self.last_left.clear();
            self.last_left.extend_from_slice(&left_buf[..rendered]);
            self.last_right.clear();
            self.last_right.extend_from_slice(&right_buf[..rendered]);
        }
        self.planar_left_buf = left_buf;
        self.planar_right_buf = right_buf;
        rendered
    }

    /// Returns the byte offset of the pre-allocated left planar `f32` buffer in WASM linear memory.
    #[must_use]
    pub fn planar_left_ptr(&self) -> *const f32 {
        <[f32]>::as_ptr(&self.planar_left_buf)
    }

    /// Returns the byte offset of the pre-allocated right planar `f32` buffer in WASM linear memory.
    #[must_use]
    pub fn planar_right_ptr(&self) -> *const f32 {
        <[f32]>::as_ptr(&self.planar_right_buf)
    }

    /// Returns the maximum stereo frame count (`4096`) rendered per `render_planar_in_place` call.
    #[must_use]
    pub fn max_planar_frames(&self) -> usize {
        <[f32]>::len(&self.planar_left_buf)
    }

    /// Renders `frames` stereo frames (automatically chunking requests larger than `4096` frames)
    /// and returns an interleaved `[L0, R0, L1, R1, ...]` `Float32Array` for Node.js/offline hosts.
    #[must_use]
    pub fn render_interleaved_block(&mut self, frames: usize) -> Vec<f32> {
        if frames == 0 {
            return Vec::new();
        }
        let mut interleaved = Vec::with_capacity(frames * STEREO_CHANNEL_COUNT);
        let mut remaining = frames;
        while remaining > 0 {
            let chunk = remaining.min(MAX_WORKLET_PLANAR_FRAMES);
            let rendered = self.render_planar_in_place(chunk);
            if rendered == 0 {
                break;
            }
            for i in 0..rendered {
                interleaved.push(self.planar_left_buf[i]);
                interleaved.push(self.planar_right_buf[i]);
            }
            remaining -= rendered;
        }
        interleaved
    }

    /// Fills the pre-allocated 768-float binary telemetry buffer (`telemetry_f32_ptr`) in place
    /// with transport, LUFS, scope, spectrum, per-track peaks, gain reduction, modulation arcs,
    /// and active source spans using zero heap allocations.
    pub fn capture_telemetry_in_place(&mut self) -> usize {
        self.capture_telemetry_in_place_internal()
    }

    /// Returns the byte offset of the pre-allocated 768-float binary telemetry buffer in WASM memory.
    #[must_use]
    pub fn telemetry_f32_ptr(&self) -> *const f32 {
        <[f32]>::as_ptr(&self.telemetry_f32_buf)
    }

    /// Returns the fixed `f32` element count (`768`) of the binary telemetry buffer.
    #[must_use]
    pub fn telemetry_f32_len(&self) -> usize {
        <[f32]>::len(&self.telemetry_f32_buf)
    }

    /// Returns a JSON manifest mapping binary telemetry slot indices to track, compressor, and modulation IDs.
    #[must_use]
    pub fn telemetry_manifest_json(&self) -> String {
        self.build_telemetry_manifest_json()
    }

    /// Selects the track feeding the 64-bin log-scale post-EQ spectrum in binary telemetry (`0` allocations).
    pub fn set_selected_telemetry_track(&mut self, track_name: &str) -> bool {
        self.set_selected_telemetry_track_internal(track_name)
    }

    /// Resets ITU-R BS.1770-4 loudness integration history and the per-track EQ FFT ring (`0` allocations).
    pub fn reset_loudness_meter(&mut self) {
        self.telemetry_ext.reset_meters();
        self.spectrum_scratch.fill(0.0);
    }

    /// Registers interleaved `f32` PCM audio once and shares a single content-deduplicated
    /// `Arc<Vec<f32>>` across `primary_name`, canonical aliases (`foo.wav`, `audio/foo.wav`,
    /// `samples/foo.wav`, `@samples/foo.wav`), and any newline-separated `aliases_newline` (`M40.1`).
    pub fn register_sample_pcm_with_aliases(
        &mut self,
        primary_name: &str,
        aliases_newline: &str,
        pcm: &[f32],
        sample_rate: f32,
        channels: usize,
    ) {
        if !sample_rate.is_finite() || sample_rate <= 0.0 || channels == 0 || pcm.len() < channels {
            return;
        }
        let aliases = expand_canonical_sample_aliases(primary_name, aliases_newline);
        if aliases.is_empty() {
            return;
        }
        let clamped_sr = sample_rate.clamp(MIN_SAMPLE_RATE_HZ, MAX_SAMPLE_RATE_HZ);
        let (candidate_vec, stored_channels) = if channels > STEREO_CHANNEL_COUNT {
            (
                mix_and_metronome::downmix_multichannel_to_stereo(pcm, channels),
                STEREO_CHANNEL_COUNT,
            )
        } else {
            let aligned_len = (pcm.len() / channels) * channels;
            (pcm[..aligned_len].to_vec(), channels.max(1))
        };
        let digest = compute_pcm_content_hash(&candidate_vec, clamped_sr, stored_channels);
        let existing_idx = self.shared_sample_buffers.iter().position(|(h, entry)| {
            *h == digest
                && entry.channels == stored_channels
                && (entry.sample_rate - clamped_sr).abs() < f32::EPSILON
                && entry.pcm.as_slice() == candidate_vec.as_slice()
        });
        let (shared_idx, shared_arc, is_new_content) = if let Some(idx) = existing_idx {
            drop(candidate_vec);
            (
                idx,
                std::sync::Arc::clone(&self.shared_sample_buffers[idx].1.pcm),
                false,
            )
        } else {
            let idx = self.shared_sample_buffers.len();
            let arc = std::sync::Arc::new(candidate_vec);
            self.shared_sample_buffers.push((
                digest,
                SharedSampleBufferEntry {
                    canonical_key: aliases[0].clone(),
                    pcm: std::sync::Arc::clone(&arc),
                    sample_rate: clamped_sr,
                    channels: stored_channels,
                },
            ));
            (idx, arc, true)
        };

        for alias in &aliases {
            self.sample_alias_arcs.insert(
                alias.clone(),
                (
                    std::sync::Arc::clone(&shared_arc),
                    clamped_sr,
                    stored_channels,
                ),
            );
            let clean = alias.trim_start_matches('@');
            let base = clean.rsplit(['/', '\\']).next().unwrap_or(clean);
            if let Some(slot) = self.alias_sample_slots.iter_mut().find(|s| s.key == *alias) {
                slot.shared_idx = shared_idx;
            } else {
                self.alias_sample_slots.push(SharedAliasSlot {
                    key: alias.clone(),
                    basename: String::from(base),
                    shared_idx,
                });
            }
        }
        if is_new_content {
            self.runtime.register_sample(
                &aliases[0],
                shared_arc.as_ref().clone(),
                clamped_sr,
                stored_channels,
            );
        }
        self.sync_registered_samples_from_bank();
        self.sync_shared_sample_aliases_to_graph();
        self.rebuild_spanning_clip_table();
        self.session_launcher.rebuild_from_runtime(&self.runtime);
        if !self.last_loaded_script.is_empty() {
            self.session_launcher
                .hydrate_cell_follow_actions_from_source(&self.last_loaded_script);
        }
    }

    /// Returns the number of unique deduplicated `Arc<Vec<f32>>` sample buffers held by this runtime (`M40.1`).
    #[must_use]
    pub fn registered_sample_unique_buffer_count(&self) -> usize {
        <[(u64, SharedSampleBufferEntry)]>::len(&self.shared_sample_buffers)
    }

    /// Returns the total number of registered sample path aliases sharing deduplicated buffers (`M40.1`).
    #[must_use]
    pub fn registered_sample_alias_count(&self) -> usize {
        self.sample_alias_arcs.len()
    }

    /// Returns `true` when `alias_a` and `alias_b` resolve to the exact same `Arc<Vec<f32>>` allocation (`M40.1`).
    #[must_use]
    pub fn sample_aliases_share_buffer(&self, alias_a: &str, alias_b: &str) -> bool {
        let key_a = alias_a.trim().to_ascii_lowercase();
        let key_b = alias_b.trim().to_ascii_lowercase();
        match (
            self.sample_alias_arcs.get(&key_a),
            self.sample_alias_arcs.get(&key_b),
        ) {
            (Some((arc_a, _, _)), Some((arc_b, _, _))) => std::sync::Arc::ptr_eq(arc_a, arc_b),
            _ => false,
        }
    }

    /// Serializes the latest real-time telemetry frame (transport, peaks, scope, spectrum) as JSON.
    ///
    /// # Errors
    ///
    /// Returns an error string if JSON serialization fails.
    pub fn capture_telemetry_json(&mut self) -> Result<String, String> {
        let frame = self.capture_telemetry_frame();
        self.telemetry_json_buf.clear();
        serde_json::to_writer(&mut self.telemetry_json_buf, &frame)
            .map_err(|err| format!("Failed to serialize RuntimeTelemetryFrame: {err}"))?;
        std::str::from_utf8(&self.telemetry_json_buf)
            .map(String::from)
            .map_err(|err| format!("Invalid UTF-8 in telemetry JSON buffer: {err}"))
    }
}

#[cfg(test)]
mod m39_1_tests;
#[cfg(test)]
mod tests;
