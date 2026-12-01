//! Off-real-time `.tona` graph compilation, schema validation, and zero-compiler
//! [`crate::WasmAudioRuntime`] installation (`ML.106c`).

use serde::{Deserialize, Serialize};
use tonalang::{
    compile,
    types::{CompiledGraph, constants::SEVERITY_ERROR},
};
use wasm_bindgen::prelude::*;

use crate::{
    TonbandWasmError, WasmAudioRuntime, WasmScriptLoadSummary,
    constants::{
        AUTO_QUANTIZE_MIN_BEAT, DEFAULT_MIN_LOOP_BEATS, LOOP_REGION_EPSILON_BEATS,
        SEEK_NOOP_EPSILON_BEATS, STOP_DECLICK_ACTIVE_EPS,
    },
    mixer_dsp_ext,
};

/// Wire schema version (`1`) for serialized [`PrecompiledScriptPayload`] JSON envelopes.
pub const PRECOMPILED_SCRIPT_SCHEMA_VERSION: u32 = 1;

const AUTO_QUANTIZE_NEXT_BAR: f64 = 1.0;
const IMMEDIATE_QUANTIZE_BARS: f64 = 0.0;
const MIN_VALID_PRECOMPILED_BPM: f64 = 1.0;
const MAX_VALID_PRECOMPILED_BPM: f64 = 1_000.0;
const MAX_VALID_PRECOMPILED_BEATS: f64 = 1_048_576.0;
const INTERNAL_SPAN_INDEX_ID_KEY: &str = "__span_index_id";
const INTERNAL_META_KEY_PREFIX: &str = "__";

/// Precompiled `.tona` graph envelope installed into [`WasmAudioRuntime`] off the audio compiler path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrecompiledScriptPayload {
    /// Envelope schema version (must equal [`PRECOMPILED_SCRIPT_SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// Pre-evaluated DSP node topology, routing connections, and scheduled musical events.
    pub graph: CompiledGraph,
    /// Formatted non-fatal compiler diagnostic messages (`"<severity>: <message>"`).
    pub diagnostics: Vec<String>,
}

/// Validates `schema_version` and all numeric bounds on `payload`, stripping process-local span IDs.
///
/// # Errors
///
/// Returns an error string on mismatched `schema_version` or any non-finite/out-of-range field.
pub fn validate_precompiled_payload(payload: &mut PrecompiledScriptPayload) -> Result<(), String> {
    if payload.schema_version != PRECOMPILED_SCRIPT_SCHEMA_VERSION {
        return Err(format!(
            "Unsupported precompiled graph schema_version {} (expected {})",
            payload.schema_version, PRECOMPILED_SCRIPT_SCHEMA_VERSION
        ));
    }
    let graph = &mut payload.graph;
    graph.section_time_scales.remove(INTERNAL_SPAN_INDEX_ID_KEY);

    if !graph.bpm.is_finite()
        || !(MIN_VALID_PRECOMPILED_BPM..=MAX_VALID_PRECOMPILED_BPM).contains(&graph.bpm)
    {
        return Err(format!(
            "Invalid precompiled graph bpm {} (expected finite {}..={})",
            graph.bpm, MIN_VALID_PRECOMPILED_BPM, MAX_VALID_PRECOMPILED_BPM
        ));
    }
    if !graph.loop_length_beats.is_finite()
        || graph.loop_length_beats <= 0.0
        || graph.loop_length_beats > MAX_VALID_PRECOMPILED_BEATS
    {
        return Err(format!(
            "Invalid precompiled graph loop_length_beats {} (expected finite (0.0..={MAX_VALID_PRECOMPILED_BEATS}])",
            graph.loop_length_beats
        ));
    }
    if let Some((start, end)) = graph.loop_region_beats
        && (!start.is_finite()
            || !end.is_finite()
            || start < 0.0
            || end <= start + LOOP_REGION_EPSILON_BEATS
            || end > MAX_VALID_PRECOMPILED_BEATS)
    {
        return Err(format!(
            "Invalid precompiled graph loop_region_beats ({start}, {end})"
        ));
    }
    if !graph.entry_beat.is_finite()
        || !(0.0..=MAX_VALID_PRECOMPILED_BEATS).contains(&graph.entry_beat)
    {
        return Err(format!(
            "Invalid precompiled graph entry_beat {}",
            graph.entry_beat
        ));
    }
    validate_graph_collections(graph)
}

fn validate_graph_collections(graph: &CompiledGraph) -> Result<(), String> {
    for &(beat, ref label) in &graph.markers {
        if !beat.is_finite() || beat < 0.0 || beat > MAX_VALID_PRECOMPILED_BEATS {
            return Err(format!(
                "Invalid precompiled graph marker '{label}' beat {beat}"
            ));
        }
    }
    for (name, &(start, dur)) in &graph.sections {
        if !start.is_finite()
            || !dur.is_finite()
            || start < 0.0
            || dur < 0.0
            || start > MAX_VALID_PRECOMPILED_BEATS
            || dur > MAX_VALID_PRECOMPILED_BEATS
        {
            return Err(format!(
                "Invalid precompiled graph section '{name}' bounds ({start}, {dur})"
            ));
        }
    }
    for (key, &scale) in &graph.section_time_scales {
        let valid = if key.starts_with(INTERNAL_META_KEY_PREFIX) {
            scale.is_finite()
        } else {
            scale.is_finite() && scale > 0.0
        };
        if !valid {
            return Err(format!(
                "Invalid precompiled graph section_time_scale '{key}': {scale}"
            ));
        }
    }
    for conn in &graph.connections {
        if let Some(amt) = conn.mod_amount
            && !amt.is_finite()
        {
            return Err(format!(
                "Non-finite mod_amount on connection '{}' -> '{}'",
                conn.source_id, conn.target_id
            ));
        }
        if let Some(off) = conn.mod_offset
            && !off.is_finite()
        {
            return Err(format!(
                "Non-finite mod_offset on connection '{}' -> '{}'",
                conn.source_id, conn.target_id
            ));
        }
    }
    for (idx, ev) in graph.events.iter().enumerate() {
        if !ev.time_in_beats.is_finite() || ev.time_in_beats > MAX_VALID_PRECOMPILED_BEATS {
            return Err(format!(
                "Invalid precompiled graph event[{idx}] time_in_beats {}",
                ev.time_in_beats
            ));
        }
    }
    for (name, buf) in &graph.sample_buffers {
        if !buf.sample_rate.is_finite()
            || buf.sample_rate <= 0.0
            || buf.channels == 0
            || buf.data.iter().any(|s| !s.is_finite())
        {
            return Err(format!(
                "Invalid precompiled graph sample_buffer '{name}' (sr={}, channels={})",
                buf.sample_rate, buf.channels
            ));
        }
    }
    Ok(())
}

/// Deserializes and validates a [`PrecompiledScriptPayload`] from `graph_json` without running
/// [`tonalang::compile`].
///
/// # Errors
///
/// Returns an error string if `graph_json` is malformed or fails [`validate_precompiled_payload`].
pub fn decode_precompiled_script_json(
    graph_json: &str,
) -> Result<PrecompiledScriptPayload, String> {
    let mut payload: PrecompiledScriptPayload = serde_json::from_str(graph_json)
        .map_err(|err| format!("Invalid precompiled graph JSON: {err}"))?;
    validate_precompiled_payload(&mut payload)?;
    Ok(payload)
}

/// Compiles `.tona` `source` off the real-time thread into a validated [`PrecompiledScriptPayload`].
///
/// # Errors
///
/// Returns [`TonbandWasmError::ScriptCompile`] on error-severity diagnostics (`"Tona compilation failed: ..."`)
/// or when no graph is produced, and [`TonbandWasmError::Serialization`] on validation failure.
pub fn try_compile_script_graph(
    source: &str,
) -> Result<PrecompiledScriptPayload, TonbandWasmError> {
    let compiled = compile(source);
    let diagnostics: Vec<String> = compiled
        .diagnostics
        .iter()
        .map(|d| format!("{}: {}", d.severity, d.message))
        .collect();
    if compiled
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
    {
        return Err(TonbandWasmError::ScriptCompile(diagnostics.join("; ")));
    }
    let mut graph = compiled.graph.ok_or_else(|| {
        TonbandWasmError::ScriptCompile(String::from("produced no compiled graph"))
    })?;
    graph.section_time_scales.remove(INTERNAL_SPAN_INDEX_ID_KEY);
    let mut payload = PrecompiledScriptPayload {
        schema_version: PRECOMPILED_SCRIPT_SCHEMA_VERSION,
        graph,
        diagnostics,
    };
    validate_precompiled_payload(&mut payload).map_err(TonbandWasmError::Serialization)?;
    Ok(payload)
}

/// Compiles `.tona` `source` off the real-time thread into a validated [`PrecompiledScriptPayload`].
///
/// # Errors
///
/// Returns `"Tona compilation failed: ..."` when any error-severity diagnostic is emitted.
pub fn compile_script_graph(source: &str) -> Result<PrecompiledScriptPayload, String> {
    try_compile_script_graph(source).map_err(|err| err.to_string())
}

/// Pure-Rust equivalent of [`compile_script_graph_json`], serializing [`PrecompiledScriptPayload`].
///
/// # Errors
///
/// Returns [`TonbandWasmError::ScriptCompile`] on compile errors or [`TonbandWasmError::Serialization`] on JSON errors.
pub fn try_compile_script_graph_json(source: &str) -> Result<String, TonbandWasmError> {
    let payload = try_compile_script_graph(source)?;
    serde_json::to_string(&payload).map_err(|err| TonbandWasmError::Serialization(err.to_string()))
}

/// Compiles `.tona` `source` off the real-time thread into a [`PrecompiledScriptPayload`] JSON string
/// (`{ schema_version: 1, graph, diagnostics }`) for [`WasmAudioRuntime::load_compiled_graph`].
///
/// # Errors
///
/// Returns `"Tona compilation failed: ..."` on compiler errors or a JSON serialization error string.
#[wasm_bindgen]
pub fn compile_script_graph_json(source: &str) -> Result<String, String> {
    try_compile_script_graph_json(source).map_err(|err| err.to_string())
}

impl WasmAudioRuntime {
    #[inline]
    pub(crate) fn resolve_auto_quantize_bars(&self) -> f64 {
        if self.runtime.is_running && self.runtime.current_beat > AUTO_QUANTIZE_MIN_BEAT {
            AUTO_QUANTIZE_NEXT_BAR
        } else {
            IMMEDIATE_QUANTIZE_BARS
        }
    }

    #[inline]
    pub(crate) fn is_duplicate_loaded_script(&self, source: &str) -> bool {
        !source.is_empty()
            && self.last_loaded_script == source
            && self.runtime.current_graph.is_some()
            && !self.last_load_summary_json.is_empty()
    }

    /// Validates `graph_json`, deduplicates identical non-empty `source`, and installs the
    /// precompiled graph without invoking [`tonalang::compile`].
    pub(crate) fn load_compiled_graph_quantized_internal(
        &mut self,
        graph_json: &str,
        source: &str,
        quantize_bars: f64,
    ) -> Result<String, String> {
        let payload = decode_precompiled_script_json(graph_json)?;
        if self.is_duplicate_loaded_script(source) {
            return Ok(self.last_load_summary_json.clone());
        }
        self.install_compiled_graph(payload.graph, payload.diagnostics, source, quantize_bars)
    }

    /// Shared post-compile DSP graph installer used by both `load_script_quantized` and
    /// `load_compiled_graph_quantized` (zero [`tonalang::compile`] invocations).
    pub(crate) fn install_compiled_graph(
        &mut self,
        mut graph: CompiledGraph,
        diag_messages: Vec<String>,
        source: &str,
        quantize_bars: f64,
    ) -> Result<String, String> {
        let bpm = graph.bpm;
        let loop_length_beats = graph.loop_length_beats;
        let loop_enabled = graph.loop_enabled;
        let node_count = graph.nodes.len();
        let event_count = graph.events.len();
        mixer_dsp_ext::prepare_graph_for_mixer_extensions(&mut graph, source);
        let (_, orig_node_samples) = self.canonicalize_graph_sample_aliases(&mut graph);

        self.loop_enabled = loop_enabled;
        if let Some((s, e)) = graph
            .loop_region_beats
            .filter(|&(s, e)| e > s + LOOP_REGION_EPSILON_BEATS)
        {
            self.loop_start_beat = s.max(0.0);
            self.loop_length_beats = e - s.max(0.0);
        } else {
            self.loop_start_beat = 0.0;
            self.loop_length_beats = loop_length_beats.max(DEFAULT_MIN_LOOP_BEATS);
        }

        self.punch_in_active = false;
        self.master_punch_in_fx.clear_all_pads();
        self.section_morph.reset();
        self.stop_declick.cancel();
        let safe_quantize_bars = if quantize_bars.is_finite() {
            quantize_bars.max(0.0)
        } else {
            0.0
        };
        let was_running = self.runtime.is_running;
        let saved_beat = self.runtime.current_beat;
        let had_existing_graph = self.runtime.current_graph.is_some();
        let prev_node_ids: Vec<audio_engine::graph::NodeId> = if was_running && had_existing_graph {
            self.lookup
                .nodes
                .iter()
                .filter(|n| n.is_generator)
                .map(|n| n.node_id)
                .collect()
        } else {
            Vec::new()
        };
        let has_active_audio = was_running
            && had_existing_graph
            && !self.last_left.is_empty()
            && self
                .last_left
                .iter()
                .chain(&self.last_right)
                .any(|&s| s.abs() > STOP_DECLICK_ACTIVE_EPS);
        if has_active_audio {
            self.capture_hot_swap_outgoing_tail_in_place();
        }
        if had_existing_graph {
            self.runtime.hot_reload_quantized(graph, safe_quantize_bars);
            if has_active_audio {
                self.runtime.wire_crossfade = None;
            }
        } else {
            self.runtime.load_graph(graph, false);
            if was_running {
                self.runtime.play();
            }
        }
        self.rebuild_precomputed_lookup(source);
        self.restore_aliased_lookup_node_paths(&orig_node_samples);
        self.install_track_polarity_nodes(source);
        self.rebuild_spanning_clip_table();
        self.session_launcher.rebuild_from_runtime(&self.runtime);
        self.session_launcher
            .hydrate_cell_follow_actions_from_source(source);
        self.rebuild_telemetry_ext(source);
        if was_running && had_existing_graph && saved_beat > SEEK_NOOP_EPSILON_BEATS {
            let retriggered_any = if safe_quantize_bars <= 0.0 {
                self.silence_all_nodes_in_place();
                self.retrigger_spanning_clips_at_beat(saved_beat, None)
            } else {
                self.retrigger_spanning_clips_at_beat(saved_beat, Some(&prev_node_ids))
            };
            if has_active_audio && (safe_quantize_bars <= 0.0 || retriggered_any) {
                self.flush_hot_swap_master_lookahead_in_place();
            }
        }
        self.reset_loudness_meter();
        if self.lookup.tracks.iter().any(|t| t.is_soloed) {
            self.sync_solo_gains_to_graph();
        }

        let summary = WasmScriptLoadSummary {
            ok: true,
            bpm,
            loop_start_beat: self.loop_start_beat,
            loop_length_beats: self.loop_length_beats,
            loop_enabled,
            node_count,
            event_count,
            diagnostics: diag_messages,
        };
        let summary_json = serde_json::to_string(&summary)
            .map_err(|err| format!("Failed to serialize WasmScriptLoadSummary: {err}"))?;
        self.last_loaded_script.clear();
        self.last_loaded_script.push_str(source);
        self.last_load_summary_json.clone_from(&summary_json);
        Ok(summary_json)
    }
}
