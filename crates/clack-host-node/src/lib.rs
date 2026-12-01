use audio_engine::{
    dsp::interleave,
    graph::{
        DataType, DataValue, GraphMessage, GraphNode, NodeDefinition, PortDefinition, Transport,
    },
};
use clack_extensions::{
    gui::{HostGui, PluginGui},
    latency::{HostLatency, HostLatencyImpl},
    log::{HostLog, HostLogImpl, LogSeverity},
    params::{
        HostParams, HostParamsImplMainThread, HostParamsImplShared, ParamClearFlags,
        ParamRescanFlags, PluginParams,
    },
    state::PluginState,
    tail::{HostTail, HostTailImpl, PluginTail},
};
use clack_host::{
    events::{
        Event, EventFlags, Match,
        event_types::{NoteOffEvent, NoteOnEvent, ParamValueEvent},
    },
    prelude::*,
    process::StartedPluginAudioProcessor,
    utils::Cookie,
};
use clap_sys::events::{
    CLAP_EVENT_TRANSPORT, CLAP_TRANSPORT_HAS_TEMPO, CLAP_TRANSPORT_HAS_TIME_SIGNATURE,
    CLAP_TRANSPORT_IS_LOOP_ACTIVE, CLAP_TRANSPORT_IS_PLAYING, CLAP_TRANSPORT_IS_RECORDING,
    clap_event_header, clap_event_transport,
};
use tracing::info;

/// Maximum number of audio channels a plugin may request per direction.
const MAX_PLUGIN_CHANNELS: usize = 256;

/// CLAP uses 32-bit fixed-point for beat/time positions: multiply seconds or
/// beats by 2^32 to obtain the fixed-point representation.
const CLAP_FIXED_POINT_FACTOR: f64 = 4_294_967_296.0;

/// Default per-channel buffer length (in frames) used for initial storage
/// allocation before the host reports the actual block size.
const DEFAULT_INITIAL_BUFFER_FRAMES: usize = 4096;

/// Type alias for the started audio processor.
pub type ClapProcessor = StartedPluginAudioProcessor<TonaRackHost>;

/// Implementation of the Clack Host Handlers for Tona.
#[derive(Debug)]
pub struct TonaRackHost;

#[derive(Debug)]
pub enum HostGuiEvent {
    ResizeHintsChanged(u64),
    RequestResize(u64, GuiSize),
    RequestShow(u64),
    RequestHide(u64),
    Closed(u64, bool),
}

#[derive(Debug)]
pub enum HostParamEvent {
    RequestFlush(u64),
    Rescan(u64, ParamRescanFlags),
    Clear(u64, clack_host::prelude::ClapId, ParamClearFlags),
    LatencyChanged(u64),
    TailChanged(u64),
}

/// Shared host data.
pub struct TonaRackHostShared {
    pub owner_id: u64,
    pub gui_event_sender: Option<crossbeam_channel::Sender<HostGuiEvent>>,
    pub param_event_sender: Option<crossbeam_channel::Sender<HostParamEvent>>,
}

impl std::fmt::Debug for TonaRackHostShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TonaRackHostShared")
            .field("owner_id", &self.owner_id)
            .finish_non_exhaustive()
    }
}
/// Main thread host data.
pub struct TonaRackHostMainThread<'a> {
    shared: &'a TonaRackHostShared,
    pub params: Option<PluginParams>,
    pub gui: Option<PluginGui>,
    pub state: Option<PluginState>,
}

impl SharedHandler<'_> for TonaRackHostShared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {}
}

impl std::fmt::Debug for TonaRackHostMainThread<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TonaRackHostMainThread")
            .field("shared", &self.shared)
            .field("params", &self.params.is_some())
            .field("gui", &self.gui.is_some())
            .field("state", &self.state.is_some())
            .finish()
    }
}

impl<'a> MainThreadHandler<'a> for TonaRackHostMainThread<'a> {
    fn initialized(&mut self, instance: InitializedPluginHandle<'a>) {
        self.params = instance.get_extension();
        self.gui = instance.get_extension();
        self.state = instance.get_extension();
    }
}

impl HostLatencyImpl for TonaRackHostMainThread<'_> {
    fn changed(&mut self) {
        if let Some(s) = &self.shared.param_event_sender
            && let Err(e) = s.try_send(HostParamEvent::LatencyChanged(self.shared.owner_id))
        {
            tracing::error!("Send failed: {}", e);
        }
    }
}

#[derive(Debug)]
pub struct TonaRackHostAudioProcessor<'a> {
    pub shared: &'a TonaRackHostShared,
}

impl<'a> AudioProcessorHandler<'a> for TonaRackHostAudioProcessor<'a> {}

impl HostTailImpl for TonaRackHostAudioProcessor<'_> {
    fn changed(&mut self) {
        if let Some(s) = &self.shared.param_event_sender
            && let Err(e) = s.try_send(HostParamEvent::TailChanged(self.shared.owner_id))
        {
            tracing::error!("Send failed: {}", e);
        }
    }
}

impl HostHandlers for TonaRackHost {
    type Shared<'a> = TonaRackHostShared;
    type MainThread<'a> = TonaRackHostMainThread<'a>;
    type AudioProcessor<'a> = TonaRackHostAudioProcessor<'a>;

    fn declare_extensions(builder: &mut HostExtensions<Self>, _: &Self::Shared<'_>) {
        builder
            .register::<HostLog>()
            .register::<HostGui>()
            .register::<HostParams>()
            .register::<HostLatency>()
            .register::<HostTail>();
    }
}

impl HostLogImpl for TonaRackHostShared {
    fn log(&self, severity: LogSeverity, message: &str) {
        if severity <= LogSeverity::Debug {
            return;
        }
        info!("[CLAP:{severity}] {message}");
    }
}

impl HostParamsImplShared for TonaRackHostShared {
    fn request_flush(&self) {
        if let Some(s) = &self.param_event_sender
            && let Err(e) = s.try_send(HostParamEvent::RequestFlush(self.owner_id))
        {
            tracing::error!("Send failed: {}", e);
        }
    }
}

impl HostParamsImplMainThread for TonaRackHostMainThread<'_> {
    fn rescan(&mut self, flags: ParamRescanFlags) {
        if let Some(s) = &self.shared.param_event_sender
            && let Err(e) = s.try_send(HostParamEvent::Rescan(self.shared.owner_id, flags))
        {
            tracing::error!("Send failed: {}", e);
        }
    }
    fn clear(&mut self, id: clack_host::prelude::ClapId, flags: ParamClearFlags) {
        if let Some(s) = &self.shared.param_event_sender
            && let Err(e) = s.try_send(HostParamEvent::Clear(self.shared.owner_id, id, flags))
        {
            tracing::error!("Send failed: {}", e);
        }
    }
}

use clack_extensions::gui::{GuiSize, HostGuiImpl};
use clack_host::host::HostError;

impl HostGuiImpl for TonaRackHostShared {
    fn resize_hints_changed(&self) {
        if let Some(s) = &self.gui_event_sender
            && let Err(e) = s.try_send(HostGuiEvent::ResizeHintsChanged(self.owner_id))
        {
            tracing::error!("Send failed: {}", e);
        }
    }
    fn request_resize(&self, size: GuiSize) -> Result<(), HostError> {
        if let Some(s) = &self.gui_event_sender
            && let Err(e) = s.try_send(HostGuiEvent::RequestResize(self.owner_id, size))
        {
            tracing::error!("Send failed: {}", e);
        }
        Ok(())
    }
    fn request_show(&self) -> Result<(), HostError> {
        if let Some(s) = &self.gui_event_sender
            && let Err(e) = s.try_send(HostGuiEvent::RequestShow(self.owner_id))
        {
            tracing::error!("Send failed: {}", e);
        }
        Ok(())
    }
    fn request_hide(&self) -> Result<(), HostError> {
        if let Some(s) = &self.gui_event_sender
            && let Err(e) = s.try_send(HostGuiEvent::RequestHide(self.owner_id))
        {
            tracing::error!("Send failed: {}", e);
        }
        Ok(())
    }
    fn closed(&self, was_destroyed: bool) {
        if let Some(s) = &self.gui_event_sender
            && let Err(e) = s.try_send(HostGuiEvent::Closed(self.owner_id, was_destroyed))
        {
            tracing::error!("Send failed: {}", e);
        }
    }
}

impl TonaRackHostShared {
    #[must_use]
    pub const fn new(
        owner_id: u64,
        gui_event_sender: Option<crossbeam_channel::Sender<HostGuiEvent>>,
        param_event_sender: Option<crossbeam_channel::Sender<HostParamEvent>>,
    ) -> Self {
        Self {
            owner_id,
            gui_event_sender,
            param_event_sender,
        }
    }
}

impl<'a> TonaRackHostMainThread<'a> {
    #[must_use]
    pub const fn new(shared: &'a TonaRackHostShared) -> Self {
        Self {
            shared,
            params: None,
            gui: None,
            state: None,
        }
    }
}

/// Configuration for an audio port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioPortConfig {
    pub name: String,
    pub channels: usize,
}

/// A `GraphNode` that wraps a CLAP plugin.
pub struct ClapNode {
    processor: Option<StartedPluginAudioProcessor<TonaRackHost>>,
    _bundle: Option<std::sync::Arc<clack_host::bundle::PluginBundle>>,
    input_ports_manager: AudioPorts,
    output_ports_manager: AudioPorts,
    pub input_port_configs: Vec<AudioPortConfig>,
    pub output_port_configs: Vec<AudioPortConfig>,
    input_storage: Vec<Vec<f32>>,
    output_storage: Vec<Vec<f32>>,
    pub event_buffer: EventBuffer,
    transport: Transport,
    current_frame: u64,
    param_queue: Vec<(u32, f64)>, // (Param ID, Value)
    owner_id: u64,
    param_update_sender: Option<crossbeam_channel::Sender<(u64, u32, f64)>>,
    output_event_buffer: EventBuffer,
    pub cached_latency: u32,
    pub cached_tail: u32,
    destruction_sender: Option<
        crossbeam_channel::Sender<(
            u64,
            clack_host::process::StoppedPluginAudioProcessor<TonaRackHost>,
        )>,
    >,
}

// SAFETY: ClapNode is only accessed from the audio thread during `process_buffer`;
// construction and destruction happen on the main thread with no concurrent access.
// The inner `StartedPluginAudioProcessor` is not accessed concurrently.
unsafe impl Send for ClapNode {}
// SAFETY: ClapNode is only accessed from the audio thread during `process_buffer`;
// construction and destruction happen on the main thread with no concurrent access.
// The inner `StartedPluginAudioProcessor` is not accessed concurrently.
unsafe impl Sync for ClapNode {}

impl ClapNode {
    /// Creates a new `ClapNode` wrapping a CLAP plugin processor.
    ///
    /// # Errors
    ///
    /// Returns an error string if the plugin requests more than
    /// `MAX_PLUGIN_CHANNELS` (`256`) input or output channels, or if
    /// initialization panics.
    pub fn new(
        processor: Option<StartedPluginAudioProcessor<TonaRackHost>>,
        bundle: Option<std::sync::Arc<clack_host::bundle::PluginBundle>>,
        input_port_configs: Vec<AudioPortConfig>,
        output_port_configs: Vec<AudioPortConfig>,
        owner_id: u64,
        param_update_sender: Option<crossbeam_channel::Sender<(u64, u32, f64)>>,
        destruction_sender: Option<
            crossbeam_channel::Sender<(
                u64,
                clack_host::process::StoppedPluginAudioProcessor<TonaRackHost>,
            )>,
        >,
    ) -> Result<Self, String> {
        let total_in_channels: usize = input_port_configs.iter().map(|c| c.channels).sum();
        let total_out_channels: usize = output_port_configs.iter().map(|c| c.channels).sum();

        if total_in_channels > MAX_PLUGIN_CHANNELS {
            return Err(format!(
                "Plugin requested too many input channels: {total_in_channels}"
            ));
        }
        if total_out_channels > MAX_PLUGIN_CHANNELS {
            return Err(format!(
                "Plugin requested too many output channels: {total_out_channels}"
            ));
        }

        let init_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let input_ports_manager =
                AudioPorts::with_capacity(total_in_channels, input_port_configs.len().max(1));
            let output_ports_manager =
                AudioPorts::with_capacity(total_out_channels, output_port_configs.len().max(1));
            Self {
                processor,
                _bundle: bundle,
                input_ports_manager,
                output_ports_manager,
                input_port_configs,
                output_port_configs,
                input_storage: vec![vec![0.0; DEFAULT_INITIAL_BUFFER_FRAMES]; total_in_channels],
                output_storage: vec![vec![0.0; DEFAULT_INITIAL_BUFFER_FRAMES]; total_out_channels],
                event_buffer: EventBuffer::new(),
                transport: Transport::default(),
                current_frame: 0,
                param_queue: Vec::new(),
                owner_id,
                param_update_sender,
                output_event_buffer: EventBuffer::new(),
                cached_latency: 0,
                cached_tail: 0,
                destruction_sender,
            }
        }));

        init_result.map_err(|e| {
            if let Some(s) = e.downcast_ref::<&str>() {
                format!("Panic during ClapNode initialization: {s}")
            } else if let Some(s) = e.downcast_ref::<String>() {
                format!("Panic during ClapNode initialization: {s}")
            } else {
                "Unknown panic during ClapNode initialization".to_string()
            }
        })
    }

    pub const fn set_processor(
        &mut self,
        processor: StartedPluginAudioProcessor<TonaRackHost>,
    ) -> Option<StartedPluginAudioProcessor<TonaRackHost>> {
        self.processor.replace(processor)
    }

    fn resize_storage(&mut self, frames: usize) {
        for buf in &mut self.input_storage {
            if buf.len() < frames {
                buf.resize(frames, 0.0);
            }
        }
        for buf in &mut self.output_storage {
            if buf.len() < frames {
                buf.resize(frames, 0.0);
            }
        }
    }

    fn copy_inputs(&mut self, inputs: &audio_engine::graph::DataBatch, frames: usize) {
        let mut channel_offset = 0;
        for (i, config) in self.input_port_configs.iter().enumerate() {
            let num_ch = config.channels;
            if let Some(DataValue::Audio(in_data)) = inputs.get(i) {
                let raw = in_data.as_raw();
                let in_channels = in_data.channels.max(1);
                let gain = in_data.gain;
                for (ch, ch_buf) in self.input_storage[channel_offset..channel_offset + num_ch]
                    .iter_mut()
                    .enumerate()
                {
                    let source_ch = ch.min(in_channels - 1);
                    for (f, slot) in ch_buf.iter_mut().enumerate().take(frames) {
                        let sample_idx = f * in_channels + source_ch;
                        *slot = if sample_idx < raw.len() {
                            raw[sample_idx] * gain
                        } else {
                            0.0
                        };
                    }
                }
            } else {
                for ch in 0..num_ch {
                    if channel_offset + ch < self.input_storage.len() {
                        self.input_storage[channel_offset + ch][0..frames].fill(0.0);
                    }
                }
            }
            channel_offset += num_ch;
        }
    }

    fn process_events(&mut self, inputs: &audio_engine::graph::DataBatch) {
        self.event_buffer.clear();

        for (id, val) in self.param_queue.drain(..) {
            self.event_buffer.push(
                &ParamValueEvent::new(
                    0,
                    ClapId::new(id),
                    Pckn::new(0u16, 0u16, 0u16, Match::All),
                    val,
                    Cookie::empty(),
                )
                .with_flags(EventFlags::IS_LIVE),
            );
        }

        for i in 0..inputs.len() {
            if let Some(DataValue::Midi(events)) = inputs.get(i) {
                for timed in events.iter() {
                    let port_index = 0u16;
                    let timing = timed.timing;
                    match timed.event {
                        audio_engine::data_model::MidiEvent::NoteOn {
                            channel,
                            note,
                            velocity,
                        } => {
                            let vel = f64::from(velocity) / 127.0;
                            self.event_buffer.push(
                                &NoteOnEvent::new(
                                    timing,
                                    Pckn::new(
                                        port_index,
                                        u16::from(channel),
                                        u16::from(note),
                                        Match::All,
                                    ),
                                    vel,
                                )
                                .with_flags(EventFlags::IS_LIVE),
                            );
                        }
                        audio_engine::data_model::MidiEvent::NoteOff { channel, note, .. } => {
                            self.event_buffer.push(
                                &NoteOffEvent::new(
                                    timing,
                                    Pckn::new(
                                        port_index,
                                        u16::from(channel),
                                        u16::from(note),
                                        Match::All,
                                    ),
                                    0.0,
                                )
                                .with_flags(EventFlags::IS_LIVE),
                            );
                        }
                        audio_engine::data_model::MidiEvent::NoteExpression {
                            channel,
                            note,
                            expression,
                        } => {
                            use clack_host::events::event_types::{
                                NoteExpressionEvent, NoteExpressionType,
                            };
                            let (expr_type, val) = match expression {
                                audio_engine::graph::NoteExpression::Volume(v) => {
                                    (NoteExpressionType::Volume, v)
                                }
                                audio_engine::graph::NoteExpression::Pan(v) => {
                                    (NoteExpressionType::Pan, v)
                                }
                                audio_engine::graph::NoteExpression::Tuning(v) => {
                                    (NoteExpressionType::Tuning, v)
                                }
                                audio_engine::graph::NoteExpression::Vibrato(v) => {
                                    (NoteExpressionType::Vibrato, v)
                                }
                                audio_engine::graph::NoteExpression::Expression(v) => {
                                    (NoteExpressionType::Expression, v)
                                }
                                audio_engine::graph::NoteExpression::Brightness(v) => {
                                    (NoteExpressionType::Brightness, v)
                                }
                                audio_engine::graph::NoteExpression::Pressure(v) => {
                                    (NoteExpressionType::Pressure, v)
                                }
                            };
                            self.event_buffer.push(
                                &NoteExpressionEvent::new(
                                    timing,
                                    Pckn::new(
                                        port_index,
                                        u16::from(channel),
                                        u16::from(note),
                                        Match::All,
                                    ),
                                    expr_type,
                                    val,
                                )
                                .with_flags(EventFlags::IS_LIVE),
                            );
                        }
                        audio_engine::data_model::MidiEvent::ControlChange {
                            channel,
                            controller,
                            value,
                        } => {
                            use clack_host::events::event_types::MidiEvent as ClapMidiEvent;
                            let mut data = [0u8; 3];
                            data[0] = 0xB0 | (channel & 0x0F);
                            data[1] = controller & 0x7F;
                            data[2] = (value * 127.0).clamp(0.0, 127.0) as u8;
                            self.event_buffer.push(
                                &ClapMidiEvent::new(timing, port_index, data)
                                    .with_flags(EventFlags::IS_LIVE),
                            );
                        }
                        audio_engine::data_model::MidiEvent::PitchBend { channel, value } => {
                            use clack_host::events::event_types::MidiEvent as ClapMidiEvent;
                            let mut data = [0u8; 3];
                            data[0] = 0xE0 | (channel & 0x0F);
                            let mapped_value =
                                (f32::midpoint(value, 1.0) * 16383.0).clamp(0.0, 16383.0) as u16;
                            data[1] = (mapped_value & 0x7F) as u8;
                            data[2] = ((mapped_value >> 7) & 0x7F) as u8;
                            self.event_buffer.push(
                                &ClapMidiEvent::new(timing, port_index, data)
                                    .with_flags(EventFlags::IS_LIVE),
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    #[must_use]
    pub fn create_transport_event(
        context: &audio_engine::graph::ProcessContext,
    ) -> clap_event_transport {
        let mut flags = CLAP_TRANSPORT_HAS_TEMPO | CLAP_TRANSPORT_HAS_TIME_SIGNATURE;
        if context.transport.playing {
            flags |= CLAP_TRANSPORT_IS_PLAYING;
        }
        if context.transport.recording {
            flags |= CLAP_TRANSPORT_IS_RECORDING;
        }
        if context.transport.loop_enabled {
            flags |= CLAP_TRANSPORT_IS_LOOP_ACTIVE;
        }

        let beat_position = context.transport.position;
        let bpm = f64::from(context.transport.bpm);
        let seconds_position = if bpm > 0.0 {
            beat_position * (60.0 / bpm)
        } else {
            0.0
        };
        let (tsig_num, tsig_denom) = context.transport.get_time_signature(beat_position);

        clap_event_transport {
            header: clap_event_header {
                size: std::mem::size_of::<clap_event_transport>() as u32,
                type_: CLAP_EVENT_TRANSPORT,
                flags: 0,
                space_id: 0,
                time: 0,
            },
            flags,
            song_pos_beats: (beat_position * CLAP_FIXED_POINT_FACTOR) as i64,
            song_pos_seconds: (seconds_position * CLAP_FIXED_POINT_FACTOR) as i64,
            tempo: bpm,
            tempo_inc: 0.0,
            loop_start_beats: (context.transport.loop_start * CLAP_FIXED_POINT_FACTOR) as i64,
            loop_end_beats: (context.transport.loop_end * CLAP_FIXED_POINT_FACTOR) as i64,
            loop_start_seconds: 0,
            loop_end_seconds: 0,
            bar_start: 0,
            bar_number: 0,
            tsig_num,
            tsig_denom,
        }
    }

    /// Forwards any parameter value events emitted by the plugin into `output_event_buffer`
    /// over `param_update_sender`.
    pub fn forward_output_events(&self) {
        if let Some(sender) = &self.param_update_sender {
            let out_events = self.output_event_buffer.as_input();
            for event in &out_events {
                if let Some(param_event) = event.as_event::<ParamValueEvent>()
                    && let Some(pid) = param_event.param_id()
                {
                    let id = u32::from(pid);
                    if let Err(e) = sender.try_send((self.owner_id, id, param_event.value())) {
                        tracing::error!("Send failed: {}", e);
                    }
                }
            }
        }
    }
}

impl Drop for ClapNode {
    fn drop(&mut self) {
        if let Some(processor) = self.processor.take() {
            let stopped = processor.stop_processing();
            if let Some(sender) = &self.destruction_sender
                && let Err(e) = sender.try_send((self.owner_id, stopped))
            {
                tracing::error!("Send failed: {}", e);
            }
        }
    }
}

impl std::fmt::Debug for ClapNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClapNode")
            .field("input_port_configs", &self.input_port_configs)
            .field("loaded", &self.processor.is_some())
            .finish_non_exhaustive()
    }
}

impl GraphNode for ClapNode {
    audio_engine::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        let mut inputs = Vec::new();
        for config in &self.input_port_configs {
            inputs.push(PortDefinition::new(
                config.name.clone(),
                vec![DataType::Audio],
                audio_engine::graph::PortType::Mandatory,
                "Audio input",
            ));
        }
        inputs.push(PortDefinition::new(
            "midi",
            vec![DataType::Midi],
            audio_engine::graph::PortType::Optional,
            "MIDI event input for hosted plugin instruments",
        ));

        let mut outputs = Vec::new();
        for config in &self.output_port_configs {
            outputs.push(PortDefinition::new(
                config.name.clone(),
                vec![DataType::Audio],
                audio_engine::graph::PortType::Mandatory,
                "Audio output",
            ));
        }

        NodeDefinition {
            name: "ClapNode".into(),
            inputs,
            outputs,
        }
    }

    fn latency_samples(&self) -> u32 {
        self.cached_latency
    }

    fn tail_samples(&self) -> u32 {
        self.cached_tail
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let DataValue::Control(val) = value
            && let Ok(id) = name.parse::<u32>()
        {
            self.param_queue.push((id, f64::from(val)));
        }
    }

    fn handle_message(&mut self, msg: GraphMessage) {
        match msg {
            GraphMessage::UpdateLatency(l) => {
                self.cached_latency = l;
            }
            GraphMessage::UpdateTail(t) => {
                self.cached_tail = t;
            }
            _ => {}
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: audio_engine::graph::DataBatch,
        frames: usize,
        pool: &mut audio_engine::graph::AudioBufferPool,
        context: &audio_engine::graph::ProcessContext,
    ) -> audio_engine::graph::DataBatch {
        self.transport = context.transport.clone();

        self.resize_storage(frames);

        self.copy_inputs(&inputs, frames);

        self.event_buffer.clear();
        self.output_event_buffer.clear();

        let transport_event = Self::create_transport_event(context);

        self.process_events(&inputs);
        inputs.clear(pool);

        let mut process_succeeded = false;

        if let Some(processor) = &mut self.processor {
            if let Some(tail_ext) = processor
                .shared_plugin_handle()
                .get_extension::<PluginTail>()
            {
                let handle = processor.plugin_handle();
                let tail = tail_ext.get(&handle);
                self.cached_tail = match tail {
                    clack_extensions::tail::TailLength::Finite(samples) => samples,
                    clack_extensions::tail::TailLength::Infinite => u32::MAX,
                };
            }

            let mut remaining_inputs: &mut [Vec<f32>] = &mut self.input_storage;
            let input_ports = self.input_port_configs.iter().map(|config| {
                let num_ch = config.channels;
                let slice = core::mem::take(&mut remaining_inputs);
                let (current_slice, next_remaining) = slice.split_at_mut(num_ch);
                remaining_inputs = next_remaining;
                let iter = current_slice
                    .iter_mut()
                    .map(|buf| clack_host::prelude::InputChannel {
                        buffer: &mut buf[0..frames],
                        is_constant: false,
                    });
                clack_host::prelude::AudioPortBuffer {
                    latency: 0,
                    channels: clack_host::prelude::AudioPortBufferType::f32_input_only(iter),
                }
            });

            let mut remaining_outputs: &mut [Vec<f32>] = &mut self.output_storage;
            let output_ports = self.output_port_configs.iter().map(|config| {
                let num_ch = config.channels;
                let slice = core::mem::take(&mut remaining_outputs);
                let (current_slice, next_remaining) = slice.split_at_mut(num_ch);
                remaining_outputs = next_remaining;
                let iter = current_slice.iter_mut().map(|buf| &mut buf[0..frames]);
                clack_host::prelude::AudioPortBuffer {
                    latency: 0,
                    channels: clack_host::prelude::AudioPortBufferType::f32_output_only(iter),
                }
            });

            let input_events = self.event_buffer.as_input();
            let mut output_events = self.output_event_buffer.as_output();

            let input_buffers = self.input_ports_manager.with_input_buffers(input_ports);
            let mut output_buffers = self.output_ports_manager.with_output_buffers(output_ports);

            self.current_frame = context.transport.position_samples as u64;

            match processor.process(
                &input_buffers,
                &mut output_buffers,
                &input_events,
                &mut output_events,
                None,
                // SAFETY: Standard CLAP FFI interface invocation across C boundaries.
                Some(unsafe { &*(&raw const transport_event).cast() }),
            ) {
                Ok(_) => {
                    process_succeeded = true;
                }
                Err(e) => {
                    tracing::error!("CLAP process error: {:?}", e);
                }
            }
        } else {
            // Passthrough when no external CLAP plugin processor is loaded yet
            let copy_chs = self.input_storage.len().min(self.output_storage.len());
            for ch in 0..copy_chs {
                let copy_len = frames
                    .min(self.input_storage[ch].len())
                    .min(self.output_storage[ch].len());
                self.output_storage[ch][..copy_len]
                    .copy_from_slice(&self.input_storage[ch][..copy_len]);
            }
        }

        if process_succeeded {
            self.forward_output_events();
        }

        let mut ch_refs: [&[f32]; MAX_PLUGIN_CHANNELS] = [&[]; MAX_PLUGIN_CHANNELS];
        let mut out_ch_offset = 0;
        for config in &self.output_port_configs {
            let num_ch = config.channels.min(MAX_PLUGIN_CHANNELS);
            let mut out_interleaved = pool.get_audio_buffer(frames, num_ch);
            if out_interleaved.frames() != frames || out_interleaved.channels() != num_ch {
                out_interleaved.resize(frames, num_ch, 0.0);
            }

            let raw = out_interleaved.as_raw_mut();
            for (ch, slot) in ch_refs.iter_mut().enumerate().take(num_ch) {
                *slot = self.output_storage[out_ch_offset + ch].as_slice();
            }
            interleave(&ch_refs[..num_ch], frames, raw);
            inputs.push(DataValue::Audio(out_interleaved));
            out_ch_offset += config.channels;
        }

        inputs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transport_event_uses_position_directly_as_beats() {
        let transport = Transport {
            bpm: 120.0,
            position: 8.0, // 8 beats at 120 BPM = 4.0 seconds
            playing: true,
            ..Transport::default()
        };
        let ctx = audio_engine::graph::ProcessContext {
            transport: &transport,
            ..audio_engine::graph::ProcessContext::default()
        };
        let ev = ClapNode::create_transport_event(&ctx);
        let expected_beats = (8.0 * CLAP_FIXED_POINT_FACTOR) as i64;
        let expected_seconds = (4.0 * CLAP_FIXED_POINT_FACTOR) as i64;
        assert_eq!(ev.song_pos_beats, expected_beats);
        assert_eq!(ev.song_pos_seconds, expected_seconds);
    }

    #[test]
    fn test_forward_output_events_sends_param_updates() {
        let (tx, rx) = crossbeam_channel::bounded(4);
        let mut node = ClapNode::new(
            None,
            None,
            vec![AudioPortConfig {
                name: "in".into(),
                channels: 2,
            }],
            vec![AudioPortConfig {
                name: "out".into(),
                channels: 2,
            }],
            7,
            Some(tx),
            None,
        )
        .expect("ClapNode creation should succeed");

        node.output_event_buffer.push(&ParamValueEvent::new(
            0,
            ClapId::new(42),
            Pckn::new(0u16, 0u16, 0u16, Match::All),
            0.75,
            Cookie::empty(),
        ));
        node.forward_output_events();

        let forwarded = rx.try_recv().expect("ParamValueEvent should be forwarded");
        assert_eq!(forwarded.0, 7);
        assert_eq!(forwarded.1, 42);
        assert!((forwarded.2 - 0.75).abs() < 1e-9);
    }
}
