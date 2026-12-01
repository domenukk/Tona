//! WebAssembly `AudioWorklet` and browser modular DSP graph bindings for `audio_engine`.
//!
//! Exposes `WasmAudioEngine` as a thin `#[wasm_bindgen]` wrapper around
//! [`crate::embedded_graph::EmbeddedModularGraph`] with 100% method parity with
//! `tonband_wasm::WasmModularGraph`.

#[cfg(feature = "realtime-cpal")]
use alloc::format;
use alloc::{string::String, vec::Vec};
use core::fmt;

#[cfg(feature = "realtime-cpal")]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use wasm_bindgen::prelude::*;

use crate::embedded_graph::EmbeddedModularGraph;

/// WebAssembly modular DSP graph wrapper around [`EmbeddedModularGraph`].
#[wasm_bindgen]
pub struct WasmAudioEngine {
    inner: EmbeddedModularGraph,
    #[cfg(feature = "realtime-cpal")]
    cpal_stream: Option<cpal::Stream>,
}

impl fmt::Debug for WasmAudioEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WasmAudioEngine")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

#[wasm_bindgen]
impl WasmAudioEngine {
    /// Creates a new stereo `WasmAudioEngine` at `sample_rate` Hz (`8000.0..=192000.0`).
    #[must_use]
    #[wasm_bindgen(constructor)]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            inner: EmbeddedModularGraph::new(sample_rate),
            #[cfg(feature = "realtime-cpal")]
            cpal_stream: None,
        }
    }

    /// Creates a new `WasmAudioEngine` with an explicit hardware channel count (`1..=8`) and `f64` sample rate.
    #[must_use]
    pub fn with_channels(hardware_channels: usize, sample_rate: f64) -> Self {
        Self {
            inner: EmbeddedModularGraph::with_channels(hardware_channels, sample_rate),
            #[cfg(feature = "realtime-cpal")]
            cpal_stream: None,
        }
    }

    /// Returns the configured hardware output channel count (`1..=8`).
    #[must_use]
    pub fn hardware_channels(&self) -> usize {
        self.inner.hardware_channels()
    }

    /// Spawns and activates a DSP module from `ModuleRegistry` under `node_id`.
    ///
    /// # Errors
    ///
    /// Returns an error string if `module_type` is not registered or if rebuilding graph topology fails.
    pub fn spawn_node(&mut self, node_id: u32, module_type: &str) -> Result<bool, String> {
        self.inner.spawn_node(node_id, module_type)
    }

    /// Removes `node_id` and any incident wires/modulations from the graph, rebuilding topology.
    pub fn despawn_node(&mut self, node_id: u32) -> bool {
        self.inner.despawn_node(node_id)
    }

    /// Connects `from_port` on `from_node` to `to_port` on `to_node` and recompiles topology.
    ///
    /// # Errors
    ///
    /// Returns an error string if either node ID does not exist, either port name cannot be resolved,
    /// or compiling the updated topology fails.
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

    /// Disconnects a previously wired connection between `from_port` on `from_node` and `to_port`
    /// on `to_node`.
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

    /// Connects output `source_port` of `source_node` to modulate `target_param` on `target_node`.
    ///
    /// # Errors
    ///
    /// Returns an error string if nodes, port index, parameter name, or amount are invalid.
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

    /// Removes a modulation binding previously added via [`Self::connect_modulation`].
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

    /// Resolves `param_name` on `node_id` to a dense `u32` index (`-1` if not found).
    #[must_use]
    pub fn resolve_param_index(&self, node_id: u32, param_name: &str) -> i32 {
        self.inner.resolve_param_index(node_id, param_name)
    }

    /// Updates `param_index` on `node_id` in O(1) with zero heap allocations.
    pub fn set_node_parameter_fast(&mut self, node_id: u32, param_index: u32, value: f32) -> bool {
        self.inner
            .set_node_parameter_fast(node_id, param_index, value)
    }

    /// Updates `param_name` on `node_id` in real time, rejecting `NaN`/`±Inf` values.
    pub fn set_node_parameter(&mut self, node_id: u32, param_name: &str, value: f32) -> bool {
        self.inner.set_node_parameter(node_id, param_name, value)
    }

    /// Reads the current value of `param_name` on `node_id`, or `None` if unknown.
    #[must_use]
    pub fn get_node_parameter(&self, node_id: u32, param_name: &str) -> Option<f32> {
        self.inner.get_node_parameter(node_id, param_name)
    }

    /// Loads interleaved `f32` PCM sample data onto `node_id` (`Sampler`, `Convolution`, `Granular`, etc.).
    ///
    /// # Errors
    ///
    /// Returns an error string if `node_id`, `root_note`, `pcm_interleaved`, `sample_rate`, or `channels` is invalid.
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

    /// Injects a sample-accurate MIDI `NoteOn` event into `node_id` with zero heap allocations.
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

    /// Injects a sample-accurate MIDI `NoteOff` event into `node_id` with zero heap allocations.
    pub fn note_off(&mut self, node_id: u32, channel: u8, note: u8, frame_offset: u32) -> bool {
        self.inner.note_off(node_id, channel, note, frame_offset)
    }

    /// Injects a sample-accurate MIDI `ControlChange` event (`0.0..=1.0`) into `node_id`.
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

    /// Injects a sample-accurate MIDI `PitchBend` event (`-1.0..=1.0`) into `node_id`.
    pub fn pitch_bend(&mut self, node_id: u32, channel: u8, value: f32, frame_offset: u32) -> bool {
        self.inner.pitch_bend(node_id, channel, value, frame_offset)
    }

    /// Releases sustain pedal and all active voices on `node_id` with zero heap allocations.
    pub fn all_notes_off(&mut self, node_id: u32) -> bool {
        self.inner.all_notes_off(node_id)
    }

    /// Starts or pauses transport playback.
    pub fn set_playing(&mut self, playing: bool) {
        self.inner.set_playing(playing);
    }

    /// Updates the transport tempo in BPM (`20.0..=300.0`).
    pub fn set_tempo(&mut self, bpm: f32) {
        self.inner.set_tempo(bpm);
    }

    /// Renders `left_out.len().min(right_out.len())` stereo frames into caller-supplied planar slices.
    pub fn render_planar_block(&mut self, left_out: &mut [f32], right_out: &mut [f32]) -> usize {
        self.inner.render_planar_block(left_out, right_out)
    }

    /// Renders `frames.min(4096)` stereo samples into pre-allocated WASM linear memory buffers
    /// (`planar_left_ptr` / `planar_right_ptr`) with zero WASM allocations and zero JS copies.
    pub fn render_planar_in_place(&mut self, frames: usize) -> usize {
        self.inner.render_planar_in_place(frames)
    }

    /// Returns a pointer to the pre-allocated left planar buffer in WASM linear memory.
    #[must_use]
    pub fn planar_left_ptr(&self) -> *const f32 {
        self.inner.planar_left_ptr()
    }

    /// Returns a pointer to the pre-allocated right planar buffer in WASM linear memory.
    #[must_use]
    pub fn planar_right_ptr(&self) -> *const f32 {
        self.inner.planar_right_ptr()
    }

    /// Returns the maximum frame count (`4096`) supported by [`Self::render_planar_in_place`].
    #[must_use]
    pub fn max_planar_frames(&self) -> usize {
        self.inner.max_planar_frames()
    }

    /// Renders `frames` stereo samples as an interleaved `[L0, R0, L1, R1, ...]` buffer.
    #[must_use]
    pub fn render_interleaved_block(&mut self, frames: usize) -> Vec<f32> {
        self.inner.render_interleaved_block(frames)
    }

    /// Returns the number of active nodes currently spawned in the graph.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.inner.node_count()
    }

    /// Returns the sum of active polyphonic voices across all spawned nodes.
    #[must_use]
    pub fn active_voice_count(&self) -> u32 {
        self.inner.active_voice_count()
    }

    /// Returns the active polyphonic voice count on `node_id`.
    #[must_use]
    pub fn node_active_voices(&self, node_id: u32) -> u32 {
        self.inner.node_active_voices(node_id)
    }

    /// Returns the compensated plugin delay latency in samples at the master output.
    #[must_use]
    pub fn total_latency_samples(&self) -> u32 {
        self.inner.total_latency_samples()
    }

    /// Returns the peak linear amplitude of the left channel from the latest block.
    #[must_use]
    pub fn peak_left(&self) -> f32 {
        self.inner.peak_left()
    }

    /// Returns the peak linear amplitude of the right channel from the latest block.
    #[must_use]
    pub fn peak_right(&self) -> f32 {
        self.inner.peak_right()
    }

    /// Returns the stereo RMS level from the latest rendered block.
    #[must_use]
    pub fn rms_level(&self) -> f32 {
        self.inner.rms_level()
    }

    /// Deterministically resets all DSP nodes, delay lines, and transport counters while preserving
    /// topology, modulation bindings, parameters, and loaded samples.
    pub fn reset(&mut self) {
        self.inner.reset();
    }

    /// Processes interleaved samples directly into `output`.
    pub fn process(&mut self, output: &mut [f32]) {
        self.inner.process(output);
    }

    /// Processes `frames` interleaved samples into internal WASM linear memory and returns a pointer.
    #[must_use]
    pub fn process_wasm(&mut self, frames: usize) -> *const f32 {
        self.inner.process_wasm(frames)
    }

    /// Drains deferred garbage-collection queues outside the real-time callback.
    pub fn poll_gc(&mut self) {
        self.inner.poll_gc();
    }

    /// Serializes summaries of all available `ModuleRegistry` modules as JSON.
    ///
    /// # Errors
    ///
    /// Returns an error string if JSON serialization fails.
    pub fn list_available_modules_json() -> Result<String, String> {
        EmbeddedModularGraph::list_available_modules_json()
    }

    /// Serializes the full port and parameter descriptor for `module_type` as JSON.
    ///
    /// # Errors
    ///
    /// Returns an error string if `module_type` is unknown or if JSON serialization fails.
    pub fn module_descriptor_json(module_type: &str) -> Result<String, String> {
        EmbeddedModularGraph::module_descriptor_json(module_type)
    }

    /// Starts the default browser/WebAudio CPAL output stream when `realtime-cpal` is enabled,
    /// retaining ownership of the stream handle on `self` instead of leaking via `mem::forget`.
    ///
    /// # Errors
    ///
    /// Returns an error if the audio state was already consumed, no default output device or
    /// stream configuration is available, or building/playing the CPAL output stream fails.
    #[cfg(feature = "realtime-cpal")]
    pub fn start_cpal(&mut self) -> Result<bool, String> {
        let Some((mut state, rx)) = self.inner.take_state_for_external_driver() else {
            return Err(String::from("Audio state already taken or uninitialized"));
        };

        let host = cpal::default_host();
        let Some(device) = host.default_output_device() else {
            crate::logging::error!("No default output device available");
            return Err(String::from("No default output device available"));
        };

        let config = match device.default_output_config() {
            Ok(c) => c,
            Err(e) => {
                crate::logging::error!("Failed to get default output config: {e:?}");
                return Err(format!("Failed to get default output config: {e:?}"));
            }
        };

        let config_stream: cpal::StreamConfig = config.into();
        state.hardware_channels = config_stream.channels as usize;
        state.sample_rate = f64::from(config.sample_rate());

        let stream = match device.build_output_stream(
            config_stream,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                data.fill(0.0);
                state.process(data, None, &rx);
            },
            move |err| {
                crate::logging::error!("CPAL Stream Error: {err}");
            },
            None,
        ) {
            Ok(s) => s,
            Err(e) => {
                crate::logging::error!("Failed to build output stream: {e:?}");
                return Err(format!("Failed to build output stream: {e:?}"));
            }
        };

        if let Err(e) = stream.play() {
            crate::logging::error!("Failed to play stream: {e:?}");
            return Err(format!("Failed to play stream: {e:?}"));
        }

        self.cpal_stream = Some(stream);
        Ok(true)
    }
}
