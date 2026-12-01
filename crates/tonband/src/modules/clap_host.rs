//! Out-of-process CLAP plugin host node (`ClapNode`) backed by Track 3A's
//! binary planar SHM + dual `KernelEventPair` + global `ProcessWatchdog`.

use audio_engine_macros::audio_node;
use phc::MAX_AUX_OUTPUTS;

pub use super::vst3::oop_runtime::{OopHostPresence, OopHostPresenceEmpty};
use super::{
    plugin_host_common as phc,
    vst3::oop_runtime::{
        OopAudioScratch, OopBlockExecParams, collect_mod_param_ids, open_host_echo_shm,
        poll_oop_status, preseeded_param_value_map, query_initial_param_descriptors,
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

const DEFAULT_INIT_SAMPLE_RATE: f32 = 48_000.0;
const DEFAULT_INIT_MAX_BLOCK_SIZE: usize = 4_096;
const DEFAULT_MAIN_CHANNELS: usize = 2;
const DECLARED_AUX_OUT_BUSES: usize = 4;
const INITIAL_CLAP_MIDI_CAP: usize = 64;
const INITIAL_CLAP_PARAM_CAP: usize = 32;
const INITIAL_CLAP_AUTO_CAP: usize = 16;
const CLAP_STDERR_LABEL: &str = "CLAP Daemon stderr";
const NO_ACTIVE_HOST_ERR: &str = "No active plugin host connected";

/// Out-of-process CLAP plugin host graph node backed by [`phc::OutOfProcessPluginHost`].
#[derive(Debug)]
#[audio_node]
#[node(name = "Clap", doc = "docs/modules/clap_host.md", leading = "source")]
#[inputs(
    audio_in(Audio, required, doc = "Audio Input"),
    param_mod_in(Audio, doc = "Audio-rate modulation input"),
    param_mod_id(Control, default = -1.0, min = -1.0, max = 100000.0, doc = "ID of the CLAP parameter to modulate"),
    midi(Midi, doc = "MIDI event input for hosted plugin instruments")
)]
#[outputs(
    audio_out(Audio, required, doc = "Main Audio Output"),
    aux_out_1(Audio, doc = "Auxiliary Output Bus 1"),
    aux_out_2(Audio, doc = "Auxiliary Output Bus 2"),
    aux_out_3(Audio, doc = "Auxiliary Output Bus 3"),
    aux_out_4(Audio, doc = "Auxiliary Output Bus 4")
)]
pub struct ClapNode {
    pub param_mod_id: f32,
    pub plugin_path: String,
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
    /// Number of auxiliary output buses reported by the plugin.
    pub num_aux_outputs: usize,
    /// Multi-parameter automation bindings: `(clap_param_id, mod_source_index)`.
    pub param_automation_map: Vec<(i32, usize)>,
    pub pending_midi: Vec<TimedMidiEvent>,
    pub pending_param_values: Vec<(u32, f64)>,
    pub current_param_values: hashbrown::HashMap<u32, f32>,
    pub param_descriptors: Vec<phc::PluginParamDescriptor>,
    pub param_name_to_id: hashbrown::HashMap<String, u32>,
    pub fallback: phc::HeadlessPluginFallback,
    last_node_id: NodeId,
    rt_scratch: OopAudioScratch,
}

impl Default for ClapNode {
    fn default() -> Self {
        Self::new("")
    }
}

impl ClapNode {
    /// Creates a new `ClapNode`, spawning `tonband-clap-host` via binary SHM v2 if `plugin_path`
    /// resolves to a valid plugin binary and the daemon executable is available.
    #[must_use]
    pub fn new(plugin_path: &str) -> Self {
        let Some(resolved) = (!plugin_path.is_empty())
            .then(|| phc::resolve_plugin_path(plugin_path))
            .flatten()
        else {
            return Self::headless(plugin_path.to_string());
        };

        let daemon_binary =
            phc::resolve_daemon_path(phc::PluginFormat::Clap.default_daemon_binary());
        if !daemon_binary.is_file() {
            crate::logging::debug!(
                "Optional CLAP daemon {} not found; using headless fallback",
                daemon_binary.display()
            );
            return Self::headless(plugin_path.to_string());
        }

        let mut config = phc::PluginHostSpawnConfig::new(
            phc::PluginFormat::Clap,
            daemon_binary,
            resolved.to_string_lossy().into_owned(),
            DEFAULT_INIT_SAMPLE_RATE,
            DEFAULT_INIT_MAX_BLOCK_SIZE,
        );
        config.stderr_label = CLAP_STDERR_LABEL;

        match Self::spawn_with_config(config) {
            Ok(mut node) => {
                node.plugin_path = plugin_path.to_string();
                node
            }
            Err(err) => {
                crate::logging::warn!(
                    "ClapNode: failed to spawn binary IPC host for '{plugin_path}': {err}"
                );
                Self::headless(plugin_path.to_string())
            }
        }
    }

    /// Spawns a `ClapNode` using an explicit [`phc::PluginHostSpawnConfig`].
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

    /// Wraps an already-spawned or attached [`phc::OutOfProcessPluginHost`] into a `ClapNode`.
    #[must_use]
    pub fn from_host(host: phc::OutOfProcessPluginHost, plugin_path: impl Into<String>) -> Self {
        let pid = host.pid();
        let shm_name = host.shm_name().to_string();
        let mmap = open_host_echo_shm(&host);
        let param_descriptors = query_initial_param_descriptors(&host, "ClapNode");
        let param_name_to_id = phc::build_param_name_map(&param_descriptors);
        let current_param_values = preseeded_param_value_map(&param_descriptors);
        let cached_latency = host.latency_samples();
        let cached_tail = host.tail_samples();
        let out_ch = DEFAULT_MAIN_CHANNELS * (1 + DECLARED_AUX_OUT_BUSES);
        let rt_scratch = OopAudioScratch::new_for_host(
            DEFAULT_MAIN_CHANNELS,
            out_ch,
            DEFAULT_INIT_MAX_BLOCK_SIZE,
        );

        Self {
            param_mod_id: -1.0,
            plugin_path: plugin_path.into(),
            daemon_pid: pid,
            shm_name,
            rpc_tx: Some(OopHostPresence),
            rpc_rx: Some(OopHostPresence),
            mmap,
            host: Some(host),
            cached_latency,
            cached_tail,
            num_aux_outputs: 0,
            param_automation_map: Vec::with_capacity(INITIAL_CLAP_AUTO_CAP),
            pending_midi: Vec::with_capacity(INITIAL_CLAP_MIDI_CAP),
            pending_param_values: Vec::with_capacity(INITIAL_CLAP_PARAM_CAP),
            current_param_values,
            param_descriptors,
            param_name_to_id,
            fallback: phc::HeadlessPluginFallback::default(),
            last_node_id: NodeId::default(),
            rt_scratch,
        }
    }

    #[must_use]
    fn headless(plugin_path: String) -> Self {
        let param_descriptors = phc::default_mock_plugin_descriptors();
        let param_name_to_id = phc::build_param_name_map(&param_descriptors);
        let current_param_values = preseeded_param_value_map(&param_descriptors);
        Self {
            param_mod_id: -1.0,
            plugin_path,
            daemon_pid: 0,
            shm_name: String::new(),
            rpc_tx: None,
            rpc_rx: None,
            mmap: None,
            host: None,
            cached_latency: 0,
            cached_tail: 0,
            num_aux_outputs: 0,
            param_automation_map: Vec::with_capacity(INITIAL_CLAP_AUTO_CAP),
            pending_midi: Vec::with_capacity(INITIAL_CLAP_MIDI_CAP),
            pending_param_values: Vec::with_capacity(INITIAL_CLAP_PARAM_CAP),
            current_param_values,
            param_descriptors,
            param_name_to_id,
            fallback: phc::HeadlessPluginFallback::default(),
            last_node_id: NodeId::default(),
            rt_scratch: OopAudioScratch::new_headless(),
        }
    }

    /// Returns a reference to the underlying out-of-process host transport, if connected.
    #[must_use]
    pub const fn host(&self) -> Option<&phc::OutOfProcessPluginHost> {
        self.host.as_ref()
    }

    /// Add a parameter automation binding (`clap_param_id`, `mod_source_index`).
    pub fn add_param_automation(&mut self, param_id: i32, mod_source: usize) {
        if !self
            .param_automation_map
            .iter()
            .any(|(id, _)| *id == param_id)
        {
            self.param_automation_map.push((param_id, mod_source));
        }
    }

    /// Remove a parameter automation binding by CLAP parameter ID.
    pub fn remove_param_automation(&mut self, param_id: i32) {
        self.param_automation_map.retain(|(id, _)| *id != param_id);
    }

    /// Clear all parameter automation bindings.
    pub fn clear_param_automation(&mut self) {
        self.param_automation_map.clear();
    }

    /// Returns discovered plugin parameter descriptors.
    #[must_use]
    pub fn parameters(&self) -> &[phc::PluginParamDescriptor] {
        &self.param_descriptors
    }

    /// Resolves a parameter display/normalized/numeric name to its CLAP parameter ID.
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

    /// Pre-allocates all RT scratch buffers for `max_frames` without sleeping or blocking.
    pub fn activate_impl(&mut self, _sample_rate: f64, max_frames: usize) {
        if self.pending_midi.capacity() < INITIAL_CLAP_MIDI_CAP {
            self.pending_midi
                .reserve(INITIAL_CLAP_MIDI_CAP - self.pending_midi.len());
        }
        if self.pending_param_values.capacity() < INITIAL_CLAP_PARAM_CAP {
            self.pending_param_values
                .reserve(INITIAL_CLAP_PARAM_CAP - self.pending_param_values.len());
        }
        if self.host.is_some() {
            let out_ch = DEFAULT_MAIN_CHANNELS * (1 + DECLARED_AUX_OUT_BUSES);
            self.rt_scratch
                .ensure_capacity(DEFAULT_MAIN_CHANNELS, out_ch, max_frames);
        }
    }

    /// Sets the number of auxiliary output buses exposed by this plugin (capped at [`MAX_AUX_OUTPUTS`]).
    pub fn set_num_aux_outputs(&mut self, count: usize) {
        self.num_aux_outputs = count.min(MAX_AUX_OUTPUTS);
        if let Some(host) = &self.host
            && !host.is_bypassed()
        {
            let aux_count = self.num_aux_outputs.min(DECLARED_AUX_OUT_BUSES);
            let total_out = (DEFAULT_MAIN_CHANNELS * (1 + aux_count)) as u32;
            if let Err(err) = host.resize_ports(
                phc::ResizePortsParams {
                    num_in_channels: DEFAULT_MAIN_CHANNELS as u32,
                    num_out_channels: total_out,
                    aux_out_buses: aux_count as u32,
                    sidechain_in_channels: 0,
                },
                phc::DEFAULT_CONTROL_RPC_TIMEOUT,
            ) {
                crate::logging::warn!("ClapNode: resize_ports({aux_count} aux) failed: {err}");
            }
        }
    }

    /// Serializes plugin state via [`phc::OutOfProcessPluginHost::save_state`].
    ///
    /// # Errors
    ///
    /// Returns an error string if no active host is connected or the control RPC fails.
    pub fn save_state(&mut self) -> Result<Vec<u8>, String> {
        let Some(host) = &self.host else {
            return Err(NO_ACTIVE_HOST_ERR.to_string());
        };
        host.save_state(phc::DEFAULT_CONTROL_RPC_TIMEOUT)
            .map_err(|err| err.to_string())
    }

    /// Restores plugin state bytes via [`phc::OutOfProcessPluginHost::load_state`].
    ///
    /// # Errors
    ///
    /// Returns an error string if no active host is connected or the control RPC fails.
    pub fn load_state(&mut self, state: &[u8]) -> Result<(), String> {
        let Some(host) = &self.host else {
            return Err(NO_ACTIVE_HOST_ERR.to_string());
        };
        host.load_state(state, phc::DEFAULT_CONTROL_RPC_TIMEOUT)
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

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        1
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
            &self.plugin_path,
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

    pub(crate) fn process(
        &mut self,
        inputs: ClapNodeInputs,
        outputs: &mut ClapNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        self.last_node_id = context.node_id;
        let has_audio_in = inputs.audio_in.as_ref().is_some_and(|b| !b.is_silent());

        let Some(host) = self.host.as_ref() else {
            if let Some(mod_in) = inputs.param_mod_in {
                pool.return_audio_buffer(mod_in);
            }
            let mut out_buf = inputs
                .audio_in
                .unwrap_or_else(|| pool.get_audio_buffer_zeroed(frames, context.channels.max(1)));
            self.fallback.process_midi_and_render(
                &mut self.pending_midi,
                inputs.midi.as_ref(),
                &mut out_buf,
                has_audio_in,
                context.sample_rate as f32,
            );
            if let Some(midi_buf) = inputs.midi {
                pool.return_midi_buffer(midi_buf);
            }
            outputs.set_audio_out(out_buf, pool);
            return;
        };

        let channels = inputs
            .audio_in
            .as_ref()
            .map_or_else(|| context.channels.max(1), AudioBuffer::channels)
            .clamp(1, phc::MAX_PLANAR_CHANNELS);
        let aux_count = self.num_aux_outputs.min(DECLARED_AUX_OUT_BUSES);
        let total_out_ch = (channels * (1 + aux_count)).min(phc::MAX_PLANAR_CHANNELS);

        self.rt_scratch
            .ensure_capacity(channels, total_out_ch, frames);
        self.rt_scratch
            .deinterleave_audio_in(inputs.audio_in.as_ref(), frames, channels);

        self.param_mod_id = inputs.param_mod_id.base();
        let mut mod_ids = [0u32; phc::MAX_MOD_SLOTS];
        let mod_count = if let Some(mod_in) = inputs.param_mod_in {
            self.rt_scratch.extract_mod_mono(&mod_in, frames);
            pool.return_audio_buffer(mod_in);
            collect_mod_param_ids(
                self.param_mod_id as i32,
                &self.param_automation_map,
                &self.param_name_to_id,
                &mut mod_ids,
            )
        } else {
            0
        };

        stage_oop_events(
            &mut self.rt_scratch,
            &mut self.pending_param_values,
            &mut self.pending_midi,
            inputs.midi.as_ref(),
            has_audio_in,
            &mut self.fallback,
        );
        if let Some(midi_buf) = inputs.midi {
            pool.return_midi_buffer(midi_buf);
        }

        let transport = phc::ShmTransport::from_engine_transport(context.transport);
        let res = run_oop_audio_block(
            host,
            &mut self.rt_scratch,
            OopBlockExecParams {
                frames,
                sample_rate: context.sample_rate as f32,
                num_in: channels,
                num_out: total_out_ch,
                mod_param_ids: &mod_ids[..mod_count],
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
            outputs.set_aux_out_1(pool.get_audio_buffer_zeroed(frames, channels), pool);
            outputs.set_aux_out_2(pool.get_audio_buffer_zeroed(frames, channels), pool);
            outputs.set_aux_out_3(pool.get_audio_buffer_zeroed(frames, channels), pool);
            outputs.set_aux_out_4(pool.get_audio_buffer_zeroed(frames, channels), pool);
        } else {
            self.cached_latency = res.latency_samples;
            self.cached_tail = res.tail_samples;
            self.rt_scratch
                .interleave_planar_out_into(0, channels, frames, &mut out_buf);

            for aux_idx in 0..DECLARED_AUX_OUT_BUSES {
                let aux_buf = if aux_idx < aux_count {
                    let mut buf = pool.get_audio_buffer_zeroed(frames, channels);
                    let start_ch = channels * (aux_idx + 1);
                    self.rt_scratch
                        .interleave_planar_out_into(start_ch, channels, frames, &mut buf);
                    buf
                } else {
                    pool.get_audio_buffer_zeroed(frames, channels)
                };
                match aux_idx {
                    0 => outputs.set_aux_out_1(aux_buf, pool),
                    1 => outputs.set_aux_out_2(aux_buf, pool),
                    2 => outputs.set_aux_out_3(aux_buf, pool),
                    _ => outputs.set_aux_out_4(aux_buf, pool),
                }
            }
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
    use crate::graph::{DataBatch, DataValue, Transport, node::GraphNode};

    const EXPECTED_OUTPUT_COUNT: usize = 5;

    #[test]
    fn test_clap_node_process_passthrough() {
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let transport = Transport {
            bpm: 120.0,
            ..Transport::default()
        };
        let mut node = ClapNode::new("");

        let mut in_samples = pool.get_audio_buffer_zeroed(64, 2);
        in_samples.as_raw_mut().fill(0.8);

        let batch = DataBatch::new(vec![DataValue::Audio(in_samples)]);
        let context = ProcessContext {
            sample_rate: 44_100.0,
            transport: &transport,
            delta_time: 1.0 / 44_100.0,
            channels: 2,
            ..ProcessContext::default()
        };
        let outputs = node.process_buffer(batch, 64, &mut pool, &context);
        let output_vec: Vec<_> = outputs.iter().collect();

        let out_buf = output_vec[0].as_audio().expect("expected audio output");
        assert_eq!(out_buf.frames(), 64);
        assert_eq!(out_buf.channels(), 2);
        assert!((out_buf.as_raw()[0] - 0.8).abs() < 1e-6);
    }

    #[test]
    fn test_clap_node_has_multi_outputs() {
        let node = ClapNode::default();
        let def = node.definition();
        assert_eq!(def.outputs.len(), EXPECTED_OUTPUT_COUNT);
        assert_eq!(def.outputs[0].name, "audio_out");
        assert_eq!(def.outputs[1].name, "aux_out_1");
        assert_eq!(def.outputs[2].name, "aux_out_2");
        assert_eq!(def.outputs[3].name, "aux_out_3");
        assert_eq!(def.outputs[4].name, "aux_out_4");
    }

    #[test]
    fn test_clap_node_set_aux_outputs_capped() {
        let mut node = ClapNode::default();
        node.set_num_aux_outputs(100);
        assert_eq!(node.num_aux_outputs, MAX_AUX_OUTPUTS);
        node.set_num_aux_outputs(3);
        assert_eq!(node.num_aux_outputs, 3);
    }

    #[test]
    fn test_clap_node_aux_outputs_with_daemon_absent() {
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut node = ClapNode::new("");
        node.set_num_aux_outputs(2);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();
        let frames = 64;

        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(pool.get_audio_buffer(frames, 2)));

        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        assert_ne!(outputs.len(), 0);
        assert!(outputs[0].as_audio().is_some());
    }

    #[test]
    fn test_clap_node_latency_defaults_to_zero() {
        let node = ClapNode::default();
        assert_eq!(node.latency_samples_impl(), 0);
    }

    #[test]
    fn test_clap_node_cached_latency_is_reported() {
        let mut node = ClapNode::default();
        node.cached_latency = 256;
        assert_eq!(node.latency_samples_impl(), 256);
    }

    #[test]
    fn test_clap_node_cached_tail_default() {
        let node = ClapNode::default();
        assert_eq!(node.cached_tail, 0);
    }

    #[test]
    fn test_clap_node_activate_non_blocking_and_zero_sleep() {
        let mut node = ClapNode::new("");
        let start = std::time::Instant::now();
        node.activate_impl(44_100.0, 512);
        assert!(
            start.elapsed() < std::time::Duration::from_millis(25),
            "activate_impl must not sleep 50 ms"
        );
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(pool.get_audio_buffer_zeroed(64, 1)));
        let outputs = node.process_buffer(batch, 64, &mut pool, &context);
        assert!(outputs[0].as_audio().is_some());
    }

    #[test]
    fn test_clap_node_repeated_process_preserves_queue_capacity() {
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut node = ClapNode::new("");
        let initial_midi_cap = node.pending_midi.capacity();
        let initial_param_cap = node.pending_param_values.capacity();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        for _ in 0..20 {
            node.handle_midi_event_impl(TimedMidiEvent {
                timing: 0,
                event: crate::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.7,
                },
            });
            node.set_parameter_impl("gain", DataValue::Control(0.5));
            let mut batch = pool.get_data_batch(1);
            let mut buf = pool.get_audio_buffer_zeroed(256, 2);
            buf.as_raw_mut().fill(0.7);
            batch.push(DataValue::Audio(buf));
            let outputs = node.process_buffer(batch, 256, &mut pool, &context);
            let out = outputs[0].as_audio().expect("audio output");
            assert_eq!(out.frames(), 256);
            assert!(node.pending_midi.capacity() >= initial_midi_cap);
            assert!(node.pending_param_values.capacity() >= initial_param_cap);
        }
    }

    #[test]
    fn test_clap_node_save_and_load_state_errors_without_host() {
        let mut node = ClapNode::default();
        assert!(node.save_state().is_err());
        assert!(node.load_state(b"preset").is_err());
    }
}
