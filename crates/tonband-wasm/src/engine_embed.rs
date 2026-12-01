//! Cross-target WebAssembly and Rust modular DSP graph SDK (`WasmModularGraph`).
//!
//! Wraps [`audio_engine::embedded_graph::EmbeddedModularGraph`] for real-time browser
//! `AudioWorkletProcessor`, Web Worker, Node.js, and native host embedding, and re-exports
//! the `Tona` compiler/editor/offline utilities from [`crate::script_tools`].

use audio_engine::embedded_graph::EmbeddedModularGraph;
pub use audio_engine::embedded_graph::{
    EmbeddedModuleDescriptor as WasmModuleDescriptor, EmbeddedModuleSummary as WasmModuleSummary,
    EmbeddedParameterDescriptor as WasmParameterDescriptor,
    EmbeddedPortDescriptor as WasmPortDescriptor,
};
use wasm_bindgen::prelude::*;

pub use crate::script_tools::{
    WasmCompileValidationReport, WasmCompletionItem, WasmDiagnosticItem,
    format_tona_script_fix_wasm, format_tona_script_wasm, get_tona_script_completions,
    get_tona_script_completions_json, render_tona_script_offline_flac_wasm,
    render_tona_script_offline_wav16_wasm, render_tona_seamless_loop_wav16_wasm,
    scrub_tona_value_in_source_wasm, try_get_tona_script_completions_json,
    try_render_tona_script_offline_flac, try_render_tona_script_offline_wav16,
    try_scrub_tona_value_in_source, try_validate_tona_script_json, validate_tona_script,
    validate_tona_script_json,
};

/// Cross-target Rust alias matching `audio_engine::wasm_api::WasmAudioEngine`.
pub type WasmAudioEngine = WasmModularGraph;

/// Real-time modular DSP graph for patching and rendering `tonband` synth, sampler, filter,
/// modulation, and mastering modules inside Node.js, Web Workers, or a browser `AudioWorkletProcessor`.
#[wasm_bindgen]
#[derive(Debug)]
pub struct WasmModularGraph {
    inner: EmbeddedModularGraph,
}

#[wasm_bindgen]
impl WasmModularGraph {
    /// Creates a new stereo `WasmModularGraph` at `sample_rate` Hz (clamped to `8000.0..=192000.0`).
    #[must_use]
    #[wasm_bindgen(constructor)]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            inner: EmbeddedModularGraph::new(sample_rate),
        }
    }

    /// Creates a new `WasmModularGraph` with an explicit hardware channel count (`1..=8`) and
    /// `sample_rate` in Hz (`8000.0..=192000.0`).
    #[must_use]
    pub fn with_channels(hardware_channels: usize, sample_rate: f64) -> Self {
        Self {
            inner: EmbeddedModularGraph::with_channels(hardware_channels, sample_rate),
        }
    }

    /// Returns the configured hardware output channel count (`1..=8`).
    #[must_use]
    pub fn hardware_channels(&self) -> usize {
        self.inner.hardware_channels()
    }

    /// Spawns and activates a registered DSP module (such as `"PolySynth"`, `"ZdfFilter"`,
    /// `"Sampler"`, `"Reverb"`, or `"MasterBus"`) under `node_id`.
    ///
    /// # Errors
    ///
    /// Returns an error string if `module_type` is unknown or if compiling the updated topology fails.
    pub fn spawn_node(&mut self, node_id: u32, module_type: &str) -> Result<bool, String> {
        self.inner.spawn_node(node_id, module_type)
    }

    /// Removes `node_id` and all incident audio/modulation cables from the graph, rebuilding topology.
    pub fn despawn_node(&mut self, node_id: u32) -> bool {
        self.inner.despawn_node(node_id)
    }

    /// Connects output `from_port` on `from_node` to input `to_port` on `to_node` and rebuilds topology.
    ///
    /// # Errors
    ///
    /// Returns an error string if either node has not been spawned, either port name does not exist,
    /// or topology compilation fails.
    pub fn connect_nodes(
        &mut self,
        from_node: u32,
        from_port: &str,
        to_node: u32,
        to_port: &str,
    ) -> Result<bool, String> {
        self.inner
            .connect_nodes(from_node, from_port, to_node, to_port)
    }

    /// Disconnects a previously wired cable between `from_port` on `from_node` and `to_port` on `to_node`.
    ///
    /// # Errors
    ///
    /// Returns an error string if either node or port name is invalid or topology recompilation fails.
    pub fn disconnect_nodes(
        &mut self,
        from_node: u32,
        from_port: &str,
        to_node: u32,
        to_port: &str,
    ) -> Result<bool, String> {
        self.inner
            .disconnect_nodes(from_node, from_port, to_node, to_port)
    }

    /// Connects output `source_port` of `source_node` (for example `"Lfo"`) to modulate `target_param`
    /// on `target_node` with depth `amount`.
    ///
    /// # Errors
    ///
    /// Returns an error string if either node, `source_port`, `target_param`, or `amount` is invalid.
    pub fn connect_modulation(
        &mut self,
        source_node: u32,
        source_port: usize,
        target_node: u32,
        target_param: &str,
        amount: f32,
    ) -> Result<bool, String> {
        self.inner
            .connect_modulation(source_node, source_port, target_node, target_param, amount)
    }

    /// Removes a modulation binding previously added via `connect_modulation`.
    pub fn disconnect_modulation(
        &mut self,
        source_node: u32,
        source_port: usize,
        target_node: u32,
        target_param: &str,
    ) -> bool {
        self.inner
            .disconnect_modulation(source_node, source_port, target_node, target_param)
    }

    /// Designates `node_id` as the master audio output node.
    pub fn set_master_output(&mut self, node_id: u32) -> bool {
        self.inner.set_master_output(node_id)
    }

    /// Resolves `param_name` on `node_id` once at setup time to its dense index (`-1` if unknown)
    /// for O(1) zero-allocation updates via `set_node_parameter_fast`.
    #[must_use]
    pub fn resolve_param_index(&self, node_id: u32, param_name: &str) -> i32 {
        self.inner.resolve_param_index(node_id, param_name)
    }

    /// Updates parameter `param_index` (from `resolve_param_index`) on `node_id` in O(1) with zero
    /// string or heap allocations.
    pub fn set_node_parameter_fast(&mut self, node_id: u32, param_index: u32, value: f32) -> bool {
        self.inner
            .set_node_parameter_fast(node_id, param_index, value)
    }

    /// Updates `param_name` on `node_id` in real time, rejecting `NaN` and infinite values.
    pub fn set_node_parameter(&mut self, node_id: u32, param_name: &str, value: f32) -> bool {
        self.inner.set_node_parameter(node_id, param_name, value)
    }

    /// Reads the current value of `param_name` on `node_id`, or `undefined` if unknown.
    #[must_use]
    pub fn get_node_parameter(&self, node_id: u32, param_name: &str) -> Option<f32> {
        self.inner.get_node_parameter(node_id, param_name)
    }

    /// Loads interleaved `f32` PCM sample data onto `node_id` (`"Sampler"`, `"Convolution"`,
    /// `"Granular"`, etc.) at MIDI `root_note` (`0..=127`), preserving the sample across `reset()`.
    ///
    /// # Errors
    ///
    /// Returns an error string if `node_id`, `root_note`, `pcm_interleaved`, `sample_rate`, or
    /// `channels` is invalid.
    pub fn load_sample_pcm(
        &mut self,
        node_id: u32,
        root_note: u8,
        pcm_interleaved: &[f32],
        sample_rate: f32,
        channels: usize,
    ) -> Result<bool, String> {
        self.inner
            .load_sample_pcm(node_id, root_note, pcm_interleaved, sample_rate, channels)
    }

    /// Injects a sample-accurate MIDI `NoteOn` (`note` `0..=127`, `velocity` `0.0..=1.0`) into
    /// `node_id` at `frame_offset` frames with zero heap allocations.
    pub fn note_on(
        &mut self,
        node_id: u32,
        channel: u8,
        note: u8,
        velocity: f32,
        frame_offset: u32,
    ) -> bool {
        self.inner
            .note_on(node_id, channel, note, velocity, frame_offset)
    }

    /// Injects a sample-accurate MIDI `NoteOff` (`note` `0..=127`) into `node_id` at `frame_offset`
    /// frames with zero heap allocations.
    pub fn note_off(&mut self, node_id: u32, channel: u8, note: u8, frame_offset: u32) -> bool {
        self.inner.note_off(node_id, channel, note, frame_offset)
    }

    /// Injects a sample-accurate MIDI `ControlChange` (`value` in `0.0..=1.0`) into `node_id` at
    /// `frame_offset` frames with zero heap allocations.
    pub fn control_change(
        &mut self,
        node_id: u32,
        channel: u8,
        controller: u8,
        value: f32,
        frame_offset: u32,
    ) -> bool {
        self.inner
            .control_change(node_id, channel, controller, value, frame_offset)
    }

    /// Injects a sample-accurate MIDI `PitchBend` (`value` in `-1.0..=1.0`) into `node_id` at
    /// `frame_offset` frames with zero heap allocations.
    pub fn pitch_bend(&mut self, node_id: u32, channel: u8, value: f32, frame_offset: u32) -> bool {
        self.inner.pitch_bend(node_id, channel, value, frame_offset)
    }

    /// Releases the sustain pedal and all active voices on `node_id` with zero heap allocations.
    pub fn all_notes_off(&mut self, node_id: u32) -> bool {
        self.inner.all_notes_off(node_id)
    }

    /// Starts (`true`) or pauses (`false`) transport playback.
    pub fn set_playing(&mut self, playing: bool) {
        self.inner.set_playing(playing);
    }

    /// Updates transport tempo in beats per minute (`20.0..=300.0`).
    pub fn set_tempo(&mut self, bpm: f32) {
        self.inner.set_tempo(bpm);
    }

    /// Renders `Math.min(left_out.length, right_out.length)` stereo frames into caller-supplied
    /// planar `Float32Array` buffers and updates peak/RMS meters.
    pub fn render_planar_block(&mut self, left_out: &mut [f32], right_out: &mut [f32]) -> usize {
        self.inner.render_planar_block(left_out, right_out)
    }

    /// Renders up to `max_planar_frames()` (`4096`) stereo frames into pre-allocated WASM linear
    /// memory (`planar_left_ptr` / `planar_right_ptr`) with zero heap allocations and zero copies.
    pub fn render_planar_in_place(&mut self, frames: usize) -> usize {
        self.inner.render_planar_in_place(frames)
    }

    /// Returns the byte offset of the pre-allocated left planar `f32` output buffer in WASM memory.
    #[must_use]
    pub fn planar_left_ptr(&self) -> *const f32 {
        self.inner.planar_left_ptr()
    }

    /// Returns the byte offset of the pre-allocated right planar `f32` output buffer in WASM memory.
    #[must_use]
    pub fn planar_right_ptr(&self) -> *const f32 {
        self.inner.planar_right_ptr()
    }

    /// Returns the maximum stereo frame count (`4096`) rendered per `render_planar_in_place` call.
    #[must_use]
    pub fn max_planar_frames(&self) -> usize {
        self.inner.max_planar_frames()
    }

    /// Renders `frames` stereo frames and returns a new interleaved `[L0, R0, L1, R1, ...]` buffer.
    #[must_use]
    pub fn render_interleaved_block(&mut self, frames: usize) -> Vec<f32> {
        self.inner.render_interleaved_block(frames)
    }

    /// Returns the number of spawned DSP nodes currently in the graph.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.inner.node_count()
    }

    /// Returns the total active polyphonic voice count across all spawned nodes.
    #[must_use]
    pub fn active_voice_count(&self) -> u32 {
        self.inner.active_voice_count()
    }

    /// Returns the active polyphonic voice count on `node_id`.
    #[must_use]
    pub fn node_active_voices(&self, node_id: u32) -> u32 {
        self.inner.node_active_voices(node_id)
    }

    /// Returns the total compensated plugin delay latency in samples at the master output.
    #[must_use]
    pub fn total_latency_samples(&self) -> u32 {
        self.inner.total_latency_samples()
    }

    /// Returns the peak linear amplitude of the left channel from the latest rendered block.
    #[must_use]
    pub fn peak_left(&self) -> f32 {
        self.inner.peak_left()
    }

    /// Returns the peak linear amplitude of the right channel from the latest rendered block.
    #[must_use]
    pub fn peak_right(&self) -> f32 {
        self.inner.peak_right()
    }

    /// Returns the stereo RMS linear amplitude from the latest rendered block.
    #[must_use]
    pub fn rms_level(&self) -> f32 {
        self.inner.rms_level()
    }

    /// Deterministically resets all DSP filter states, delay lines, and transport counters while
    /// preserving spawned nodes, cables, modulations, parameter values, and loaded samples.
    pub fn reset(&mut self) {
        self.inner.reset();
    }

    /// Processes interleaved samples directly into `output`.
    pub fn process(&mut self, output: &mut [f32]) {
        self.inner.process(output);
    }

    /// Processes `frames` interleaved samples into internal WASM linear memory and returns its byte offset.
    #[must_use]
    pub fn process_wasm(&mut self, frames: usize) -> *const f32 {
        self.inner.process_wasm(frames)
    }

    /// Drains deferred garbage-collection queues outside the real-time audio callback.
    pub fn poll_gc(&mut self) {
        self.inner.poll_gc();
    }

    /// Returns a JSON array describing every registered DSP module (`{ name, snake_name, category, is_generator, ... }`).
    ///
    /// # Errors
    ///
    /// Returns an error string if JSON serialization fails.
    pub fn list_available_modules_json() -> Result<String, String> {
        EmbeddedModularGraph::list_available_modules_json()
    }

    /// Returns a JSON object describing all audio/MIDI ports and parameter ranges for `module_type`.
    ///
    /// # Errors
    ///
    /// Returns an error string if `module_type` is unknown or if JSON serialization fails.
    pub fn module_descriptor_json(module_type: &str) -> Result<String, String> {
        EmbeddedModularGraph::module_descriptor_json(module_type)
    }
}

impl WasmModularGraph {
    /// Returns a borrowed slice over the first `frames.min(4096)` left planar samples.
    #[must_use]
    pub fn planar_left_slice(&self, frames: usize) -> &[f32] {
        self.inner.planar_left_slice(frames)
    }

    /// Returns a borrowed slice over the first `frames.min(4096)` right planar samples.
    #[must_use]
    pub fn planar_right_slice(&self, frames: usize) -> &[f32] {
        self.inner.planar_right_slice(frames)
    }
}

/// Returns a JSON array describing every registered `tonband` DSP module
/// (`{ name, snake_name, category, is_generator, ... }`).
///
/// # Errors
///
/// Returns an error string if JSON serialization fails.
#[wasm_bindgen]
pub fn list_available_modules_json() -> Result<String, String> {
    EmbeddedModularGraph::list_available_modules_json()
}

/// Returns a JSON object describing all input/output ports and parameter bounds for `module_type`
/// (accepts canonical `PascalCase`, `snake_case`, or registered module aliases).
///
/// # Errors
///
/// Returns an error string if `module_type` is empty/unknown or if JSON serialization fails.
#[wasm_bindgen]
pub fn module_descriptor_json(module_type: &str) -> Result<String, String> {
    EmbeddedModularGraph::module_descriptor_json(module_type)
}
