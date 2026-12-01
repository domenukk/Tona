//! Out-of-process AudioUnit (`AU`) plugin host node (`AuNode`) backed by
//! Track 3A's binary planar SHM + dual `KernelEventPair` + global `ProcessWatchdog`.

use audio_engine_macros::audio_node;

use super::{
    plugin_host_common as phc,
    vst3::oop_runtime::{
        OopAudioScratch, OopBlockExecParams, OopHostPresence, open_host_echo_shm, poll_oop_status,
        preseeded_param_value_map, query_initial_param_descriptors,
        resolve_plugin_param_name_zero_alloc, run_oop_audio_block, stage_oop_events,
    },
};
use crate::{
    ProcessContext,
    buffer_pool::AudioBufferPool,
    events::TimedMidiEvent,
    graph::{AudioBuffer, NodeId},
    status::StatusUpdate,
};

#[cfg(target_os = "macos")]
const DEFAULT_INIT_SAMPLE_RATE: f32 = 48_000.0;
const DEFAULT_INIT_MAX_BLOCK_SIZE: usize = 4_096;
const DEFAULT_MAIN_CHANNELS: usize = 2;
const INITIAL_MIDI_QUEUE_CAP: usize = 64;
const INITIAL_PARAM_QUEUE_CAP: usize = 32;
#[cfg(target_os = "macos")]
const AU_STDERR_LABEL: &str = "AU Daemon stderr";
const NO_ACTIVE_HOST_ERR: &str = "No active plugin host connected";

/// Out-of-process macOS `CoreAudio` `AudioUnit` host graph node backed by [`phc::OutOfProcessPluginHost`].
#[derive(Debug)]
#[audio_node]
#[node(name = "AudioUnit", doc = "docs/modules/au.md")]
#[inputs(audio_in(Audio, required, doc = "Audio Input"))]
#[outputs(audio_out(Audio, required, doc = "Audio Output"))]
pub struct AuNode {
    pub plugin_spec: String,
    pub daemon_pid: u32,
    pub shm_name: String,
    pub rpc_tx: Option<OopHostPresence>,
    pub rpc_rx: Option<OopHostPresence>,
    /// Secondary SHM view used for stopped-mode `param_echo_ring` polling.
    /// Declared before `host` so it unmaps before `OutOfProcessPluginHost::Drop` reaps the child.
    pub mmap: Option<crate::shm::ShmRingBuffer>,
    /// Active out-of-process binary SHM + dual `KernelEventPair` + watchdog transport.
    pub host: Option<phc::OutOfProcessPluginHost>,
    pub cached_latency: u32,
    pub cached_tail: u32,
    pub pending_midi: Vec<TimedMidiEvent>,
    pub pending_param_values: Vec<(u32, f64)>,
    pub current_param_values: hashbrown::HashMap<u32, f32>,
    pub param_descriptors: Vec<phc::PluginParamDescriptor>,
    pub param_name_to_id: hashbrown::HashMap<String, u32>,
    pub fallback: phc::HeadlessPluginFallback,
    last_node_id: NodeId,
    rt_scratch: OopAudioScratch,
}

impl Default for AuNode {
    fn default() -> Self {
        Self::new()
    }
}

impl AuNode {
    /// Creates an empty headless `AuNode` until a component is loaded via
    /// [`Self::spawn_with_config`], [`Self::from_host`], or (on macOS) `load_plugin`.
    #[must_use]
    pub fn new() -> Self {
        let param_descriptors = phc::default_mock_plugin_descriptors();
        let param_name_to_id = phc::build_param_name_map(&param_descriptors);
        let current_param_values = preseeded_param_value_map(&param_descriptors);
        Self {
            plugin_spec: String::new(),
            daemon_pid: 0,
            shm_name: String::new(),
            rpc_tx: None,
            rpc_rx: None,
            mmap: None,
            host: None,
            cached_latency: 0,
            cached_tail: 0,
            pending_midi: Vec::with_capacity(INITIAL_MIDI_QUEUE_CAP),
            pending_param_values: Vec::with_capacity(INITIAL_PARAM_QUEUE_CAP),
            current_param_values,
            param_descriptors,
            param_name_to_id,
            fallback: phc::HeadlessPluginFallback::default(),
            last_node_id: NodeId::default(),
            rt_scratch: OopAudioScratch::new_headless(),
        }
    }

    /// Spawns an `AuNode` using an explicit [`phc::PluginHostSpawnConfig`].
    ///
    /// # Errors
    ///
    /// Returns [`phc::PluginTransportError`] if spawning or readiness fails.
    pub fn spawn_with_config(
        config: phc::PluginHostSpawnConfig,
    ) -> Result<Self, phc::PluginTransportError> {
        let plugin_spec = config.plugin_spec.clone();
        let host = phc::OutOfProcessPluginHost::spawn(config)?;
        Ok(Self::from_host(host, plugin_spec))
    }

    /// Wraps an already-spawned or attached [`phc::OutOfProcessPluginHost`] into an `AuNode`.
    #[must_use]
    pub fn from_host(host: phc::OutOfProcessPluginHost, plugin_spec: impl Into<String>) -> Self {
        let pid = host.pid();
        let shm_name = host.shm_name().to_string();
        let mmap = open_host_echo_shm(&host);
        let param_descriptors = query_initial_param_descriptors(&host, "AuNode");
        let param_name_to_id = phc::build_param_name_map(&param_descriptors);
        let current_param_values = preseeded_param_value_map(&param_descriptors);
        let cached_latency = host.latency_samples();
        let cached_tail = host.tail_samples();
        let rt_scratch = OopAudioScratch::new_for_host(
            DEFAULT_MAIN_CHANNELS,
            DEFAULT_MAIN_CHANNELS,
            DEFAULT_INIT_MAX_BLOCK_SIZE,
        );

        Self {
            plugin_spec: plugin_spec.into(),
            daemon_pid: pid,
            shm_name,
            rpc_tx: Some(OopHostPresence),
            rpc_rx: Some(OopHostPresence),
            mmap,
            host: Some(host),
            cached_latency,
            cached_tail,
            pending_midi: Vec::with_capacity(INITIAL_MIDI_QUEUE_CAP),
            pending_param_values: Vec::with_capacity(INITIAL_PARAM_QUEUE_CAP),
            current_param_values,
            param_descriptors,
            param_name_to_id,
            fallback: phc::HeadlessPluginFallback::default(),
            last_node_id: NodeId::default(),
            rt_scratch,
        }
    }

    /// Returns a reference to the underlying out-of-process host transport, if connected.
    #[must_use]
    pub const fn host(&self) -> Option<&phc::OutOfProcessPluginHost> {
        self.host.as_ref()
    }

    /// Spawns `tonband-au-host` for a macOS `AudioComponentDescription` triple.
    ///
    /// # Errors
    ///
    /// Returns an error string if the daemon binary is unavailable or fails to load the component.
    #[cfg(target_os = "macos")]
    pub fn load_plugin(
        &mut self,
        component_type: u32,
        component_subtype: u32,
        component_manufacturer: u32,
    ) -> Result<(), String> {
        let daemon_binary = phc::resolve_daemon_path(phc::PluginFormat::Au.default_daemon_binary());
        if !daemon_binary.is_file() {
            return Err(format!(
                "AU daemon executable not found at {}",
                daemon_binary.display()
            ));
        }
        let spec = format!("{component_type}:{component_subtype}:{component_manufacturer}");
        let mut config = phc::PluginHostSpawnConfig::new(
            phc::PluginFormat::Au,
            daemon_binary,
            spec,
            DEFAULT_INIT_SAMPLE_RATE,
            DEFAULT_INIT_MAX_BLOCK_SIZE,
        );
        config.stderr_label = AU_STDERR_LABEL;
        let loaded = Self::spawn_with_config(config).map_err(|err| err.to_string())?;
        *self = loaded;
        Ok(())
    }

    /// Returns discovered plugin parameter descriptors.
    #[must_use]
    pub fn parameters(&self) -> &[phc::PluginParamDescriptor] {
        &self.param_descriptors
    }

    /// Resolves a parameter name string to its `AudioUnit` parameter ID.
    #[must_use]
    pub fn resolve_param_name(&self, name: &str) -> Option<u32> {
        resolve_plugin_param_name_zero_alloc(&self.param_name_to_id, name)
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        let Some(v) = value.as_control() else {
            return;
        };
        if let Some(pid) = self.resolve_param_name(name) {
            self.current_param_values.insert(pid, v);
            if let Some(entry) = self
                .pending_param_values
                .iter_mut()
                .find(|(id, _)| *id == pid)
            {
                entry.1 = f64::from(v);
            } else {
                self.pending_param_values.push((pid, f64::from(v)));
            }
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        let pid = self.resolve_param_name(name)?;
        self.current_param_values
            .get(&pid)
            .copied()
            .map(crate::graph::DataValue::Control)
    }

    pub fn handle_midi_event_impl(&mut self, event: TimedMidiEvent) {
        self.pending_midi.push(event);
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        use crate::buffer_pool::Poolable;
        if let crate::graph::GraphMessage::MidiEvent(events) = message {
            self.pending_midi.extend_from_slice(&events);
            TimedMidiEvent::return_to_global(events);
        }
    }

    /// Pre-allocates RT scratch buffers for `max_frames` without blocking.
    pub fn activate_impl(&mut self, _sample_rate: f64, max_frames: usize) {
        if self.pending_midi.capacity() < INITIAL_MIDI_QUEUE_CAP {
            self.pending_midi
                .reserve(INITIAL_MIDI_QUEUE_CAP - self.pending_midi.len());
        }
        if self.pending_param_values.capacity() < INITIAL_PARAM_QUEUE_CAP {
            self.pending_param_values
                .reserve(INITIAL_PARAM_QUEUE_CAP - self.pending_param_values.len());
        }
        if self.host.is_some() {
            self.rt_scratch.ensure_capacity(
                DEFAULT_MAIN_CHANNELS,
                DEFAULT_MAIN_CHANNELS,
                max_frames,
            );
        }
    }

    /// Returns dynamic atomic plugin latency (`0` when bypassed, crashed, or hung so PDC updates automatically).
    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        if let Some(host) = &self.host {
            if host.is_bypassed() || host.is_crashed() || host.is_hung() {
                return 0;
            }
            return host.latency_samples();
        }
        self.cached_latency
    }

    /// Returns dynamic atomic plugin tail length (`0` when bypassed, crashed, or hung).
    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        if let Some(host) = &self.host {
            if host.is_bypassed() || host.is_crashed() || host.is_hung() {
                return 0;
            }
            return host.tail_samples();
        }
        self.cached_tail
    }

    #[must_use]
    pub fn is_bypassed_impl(&self) -> bool {
        self.host
            .as_ref()
            .is_some_and(phc::OutOfProcessPluginHost::is_bypassed)
    }

    /// Emits one-shot crash/hang diagnostics and drains bi-directional `param_echo_ring` updates
    /// (including while audio processing is stopped).
    #[must_use]
    pub fn poll_status_impl(&mut self) -> Option<StatusUpdate> {
        let (status, host_failed) = poll_oop_status(
            self.host.as_ref(),
            self.mmap.as_ref(),
            &mut self.rt_scratch,
            &mut self.current_param_values,
            &self.param_descriptors,
            &self.plugin_spec,
            self.last_node_id,
        );
        if host_failed {
            self.rpc_tx = None;
            self.rpc_rx = None;
            self.cached_latency = 0;
            self.cached_tail = 0;
        }
        status
    }

    /// Returns any plugin-generated MIDI events drained from `midi_out_ring`.
    #[must_use]
    pub fn get_midi_output_impl(&mut self) -> Option<Vec<TimedMidiEvent>> {
        self.rt_scratch.take_midi_output()
    }

    /// Loads opaque plugin state into the hosted `AudioUnit` via binary control RPC.
    ///
    /// # Errors
    ///
    /// Returns an error string if no active host is connected or state loading fails.
    pub fn load_state(&mut self, state: &[u8]) -> Result<(), String> {
        let Some(host) = &self.host else {
            return Err(NO_ACTIVE_HOST_ERR.to_string());
        };
        host.load_state(state, phc::DEFAULT_CONTROL_RPC_TIMEOUT)
            .map_err(|err| err.to_string())
    }

    /// Saves opaque plugin state from the hosted `AudioUnit` via binary control RPC.
    ///
    /// # Errors
    ///
    /// Returns an error string if no active host is connected or state saving fails.
    pub fn save_state(&mut self) -> Result<Vec<u8>, String> {
        let Some(host) = &self.host else {
            return Err(NO_ACTIVE_HOST_ERR.to_string());
        };
        host.save_state(phc::DEFAULT_CONTROL_RPC_TIMEOUT)
            .map_err(|err| err.to_string())
    }

    /// Requests the hosted plugin editor GUI to open via binary control RPC.
    ///
    /// # Errors
    ///
    /// Returns an error string if no active host is connected or the control RPC fails.
    pub fn show_gui(&mut self, params: phc::ShowGuiParams) -> Result<(u32, u32), String> {
        let Some(host) = &self.host else {
            return Err(NO_ACTIVE_HOST_ERR.to_string());
        };
        host.show_gui(params, phc::DEFAULT_CONTROL_RPC_TIMEOUT)
            .map_err(|err| err.to_string())
    }

    /// Requests the hosted plugin editor GUI to hide via binary control RPC.
    ///
    /// # Errors
    ///
    /// Returns an error string if no active host is connected or the control RPC fails.
    pub fn hide_gui(&mut self) -> Result<(), String> {
        let Some(host) = &self.host else {
            return Err(NO_ACTIVE_HOST_ERR.to_string());
        };
        host.hide_gui(phc::DEFAULT_CONTROL_RPC_TIMEOUT)
            .map_err(|err| err.to_string())
    }

    /// Queries the latest plugin processing latency via binary control RPC.
    ///
    /// # Errors
    ///
    /// Returns an error string if no active host is connected or the control RPC fails.
    pub fn query_latency(&mut self) -> Result<u32, String> {
        let Some(host) = &self.host else {
            return Err(NO_ACTIVE_HOST_ERR.to_string());
        };
        let latency = host
            .query_latency(phc::DEFAULT_CONTROL_RPC_TIMEOUT)
            .map_err(|err| err.to_string())?;
        self.cached_latency = latency;
        self.cached_tail = host.tail_samples();
        Ok(latency)
    }

    pub(crate) fn process(
        &mut self,
        inputs: AuNodeInputs,
        outputs: &mut AuNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        self.last_node_id = context.node_id;
        let has_audio_in = inputs.audio_in.as_ref().is_some_and(|b| !b.is_silent());

        let Some(host) = self.host.as_ref() else {
            let mut out_buf = inputs
                .audio_in
                .unwrap_or_else(|| pool.get_audio_buffer_zeroed(frames, context.channels.max(1)));
            self.fallback.process_midi_and_render(
                &mut self.pending_midi,
                None,
                &mut out_buf,
                has_audio_in,
                context.sample_rate as f32,
            );
            outputs.set_audio_out(out_buf, pool);
            return;
        };

        let channels = inputs
            .audio_in
            .as_ref()
            .map_or_else(|| context.channels.max(1), AudioBuffer::channels)
            .clamp(1, phc::MAX_PLANAR_CHANNELS);

        self.rt_scratch.ensure_capacity(channels, channels, frames);
        self.rt_scratch
            .deinterleave_audio_in(inputs.audio_in.as_ref(), frames, channels);

        stage_oop_events(
            &mut self.rt_scratch,
            &mut self.pending_param_values,
            &mut self.pending_midi,
            None,
            has_audio_in,
            &mut self.fallback,
        );

        let transport = phc::ShmTransport::from_engine_transport(context.transport);
        let res = run_oop_audio_block(
            host,
            &mut self.rt_scratch,
            OopBlockExecParams {
                frames,
                sample_rate: context.sample_rate as f32,
                num_in: channels,
                num_out: channels,
                mod_param_ids: &[],
                transport,
            },
            &mut self.current_param_values,
        );

        let mut out_buf = inputs
            .audio_in
            .unwrap_or_else(|| pool.get_audio_buffer_zeroed(frames, channels));

        if res.bypassed {
            self.cached_latency = 0;
            self.cached_tail = 0;
            if host.is_bypassed() {
                self.rpc_tx = None;
                self.rpc_rx = None;
            }
        } else {
            self.cached_latency = res.latency_samples;
            self.cached_tail = res.tail_samples;
            self.rt_scratch
                .interleave_planar_out_into(0, channels, frames, &mut out_buf);
        }

        if !has_audio_in {
            self.fallback
                .render_instrument_if_silent(&mut out_buf, context.sample_rate as f32);
        }
        outputs.set_audio_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_au_process_passthrough() {
        let mut node = AuNode::new();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 2,
            ..ProcessContext::default()
        };

        let mut batch = pool.get_data_batch(1);
        let mut in_samples = pool.get_audio_buffer_zeroed(64, 2);
        in_samples.as_raw_mut().fill(0.8);
        batch.push(DataValue::Audio(in_samples));

        let outputs = node.process_buffer(batch, 64, &mut pool, &context);

        let out_buf = outputs[0].as_audio().expect("expected audio output");
        assert_eq!(out_buf.frames(), 64);
        assert_eq!(out_buf.channels(), 2);
        assert!((out_buf.as_raw()[0] - 0.8).abs() < 1e-6);
    }

    #[test]
    fn test_au_activate_non_blocking_process() {
        let mut node = AuNode::new();
        node.activate_impl(44_100.0, 512);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(pool.get_audio_buffer_zeroed(64, 1)));
        let outputs = node.process_buffer(batch, 64, &mut pool, &context);
        assert!(outputs[0].as_audio().is_some());
    }

    #[test]
    fn test_au_latency_defaults_to_zero() {
        let node = AuNode::new();
        assert_eq!(node.latency_samples_impl(), 0);
    }

    #[test]
    fn test_au_tail_defaults_to_zero() {
        let node = AuNode::new();
        assert_eq!(node.tail_samples_impl(), 0);
    }

    #[test]
    fn test_au_cached_latency_reported() {
        let mut node = AuNode::new();
        node.cached_latency = 512;
        assert_eq!(node.latency_samples_impl(), 512);
    }

    #[test]
    fn test_au_passthrough_when_daemon_absent() {
        let mut node = AuNode::new();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 2,
            ..ProcessContext::default()
        };

        for _ in 0..10 {
            let mut batch = pool.get_data_batch(1);
            let mut in_buf = pool.get_audio_buffer_zeroed(128, 2);
            in_buf.as_raw_mut().fill(0.5);
            batch.push(DataValue::Audio(in_buf));
            let outputs = node.process_buffer(batch, 128, &mut pool, &context);
            let out = outputs[0].as_audio().expect("audio output");
            assert_eq!(out.frames(), 128);
            assert_eq!(out.channels(), 2);
        }
    }
}
