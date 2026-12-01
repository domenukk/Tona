//! System MIDI input module.
//!
//! This module provides the `MidiInputModule`, which interfaces with
//! the operating system's MIDI drivers to receive events from hardware
//! controllers.

use audio_engine::graph::{DataType, GraphNode, NodeDefinition, PortDefinition};
use bevy::prelude::*;

/// Preallocated capacity for pending MIDI events on the real-time audio thread.
const MIDI_INPUT_PENDING_CAPACITY: usize = 256;
/// Font size for the MIDI input status label on the aluminum faceplate.
const MIDI_STATUS_FONT_SIZE_PX: f32 = 11.0;

/// Audio node that provides MIDI input data from the system.
///
/// It merges events from the platform-specific MIDI backends (`CoreMIDI`,
/// `ALSA`, `WinMIDI`, `WebMIDI`) into the audio engine's graph.
#[derive(Debug)]
pub struct MidiInputNode {
    pending_events: Vec<audio_engine::data_model::TimedMidiEvent>,
}

impl Default for MidiInputNode {
    fn default() -> Self {
        Self {
            pending_events: Vec::with_capacity(MIDI_INPUT_PENDING_CAPACITY),
        }
    }
}

impl GraphNode for MidiInputNode {
    audio_engine::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "MidiInput".into(),
            inputs: vec![PortDefinition::new(
                "events",
                vec![DataType::Midi],
                audio_engine::graph::PortType::Optional,
                "Midi events to merge.",
            )],
            outputs: vec![
                PortDefinition::new(
                    "out",
                    vec![DataType::Midi],
                    audio_engine::graph::PortType::Mandatory,
                    "Main MIDI output.",
                ),
                PortDefinition::new(
                    "midi_out",
                    vec![DataType::Midi],
                    audio_engine::graph::PortType::Optional,
                    "MIDI events (Duplicate).",
                ),
            ],
        }
    }

    fn handle_message(&mut self, message: audio_engine::graph::GraphMessage) {
        if let audio_engine::graph::GraphMessage::MidiEvent(events) = message {
            use audio_engine::buffer_pool::Poolable;
            let remaining = self
                .pending_events
                .capacity()
                .saturating_sub(self.pending_events.len());
            let take = events.len().min(remaining);
            self.pending_events.extend_from_slice(&events[..take]);
            audio_engine::data_model::TimedMidiEvent::return_to_global(events);
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: audio_engine::graph::DataBatch,
        _: usize,
        pool: &mut audio_engine::graph::AudioBufferPool,
        _: &audio_engine::graph::ProcessContext,
    ) -> audio_engine::graph::DataBatch {
        use audio_engine::graph::DataValue;

        // Try to reuse input buffer 0 if present to avoid allocations/copying.
        // We use .remove(0) to take ownership if it matches DataType::Midi.
        let (mut buf0, mut buf1) = if inputs.is_empty() {
            (pool.get_midi_buffer(), pool.get_midi_buffer())
        } else {
            match inputs.remove(0) {
                DataValue::Midi(in_buf) => {
                    let mut buf1 = pool.get_midi_buffer();
                    buf1.as_vec_mut().extend_from_slice(in_buf.as_vec());
                    (in_buf, buf1)
                }
                val => {
                    val.recycle(pool);
                    (pool.get_midi_buffer(), pool.get_midi_buffer())
                }
            }
        };

        // Clear inputs to recycle any remaining buffers back to the pool.
        inputs.clear(pool);

        if !self.pending_events.is_empty() {
            // Deduplicate consecutive events to reduce potential feedback spam
            self.pending_events.dedup();
            buf0.as_vec_mut().extend_from_slice(&self.pending_events);
            buf1.as_vec_mut().extend_from_slice(&self.pending_events);
            self.pending_events.clear();
        }

        inputs.push(DataValue::Midi(buf0));
        inputs.push(DataValue::Midi(buf1));
        inputs
    }

    fn is_generator(&self) -> bool {
        true
    }
}

/// The `MidiInput` module connects physical MIDI devices to the synth.
///
/// It handles device enumeration, connection management, and translates
/// platform-specific bytes into unified `MidiEvent` structures for the
/// internal graph.
#[derive(Default, Debug)]
pub struct MidiInputModule;

/// `MidiStatusText` struct.
#[derive(Component, Debug)]
pub struct MidiStatusText;

/// Persisted state for the MIDI input module.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct MidiInputState;

crate::impl_node_state!(MidiInputState, "Midi Input", {
    fn parameter_index(&self, _: &str) -> Option<u32> {
        None
    }
});

const ICON_SVG_PATH: &str = "M12 3.5 A8.5 8.5 0 1 0 12 20.5 A8.5 8.5 0 1 0 12 3.5 M7.5 11 h0.01 M9.5 8 h0.01 M12 7 h0.01 M14.5 8 h0.01 M16.5 11 h0.01 M12 17 V13 M10 15 L12 13 L14 15";

impl crate::core::module::TonaRackModule for MidiInputModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        include_str!("../../../../docs/modules/midi_input.md")
    }
    fn name(&self) -> &'static str {
        "Midi Input"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(MidiInputState)
    }

    fn category(&self) -> &'static str {
        "IO"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(MidiInputNode::default())
    }

    fn build_ui(&self, commands: &mut bevy::prelude::Commands, parent: bevy::prelude::Entity) {
        use bevy::prelude::*;

        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );

        commands.entity(parent).with_children(|p| {
            p.spawn((
                bevy::prelude::Text::new("Waiting for MIDI..."),
                bevy::prelude::TextFont {
                    font_size: bevy::text::FontSize::Px(MIDI_STATUS_FONT_SIZE_PX),
                    ..default()
                },
                bevy::prelude::TextColor(crate::ui::theme::Theme::INK_SECONDARY),
                crate::ui::widgets::node::NodeDisplayText,
                MidiStatusText,
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ));
        });
    }
}

/// `WebMidiPlugin` struct.
#[cfg(target_arch = "wasm32")]
#[derive(Debug)]
pub struct WebMidiPlugin;

#[cfg(target_arch = "wasm32")]
impl bevy::prelude::Plugin for WebMidiPlugin {
    fn build(&self, app: &mut bevy::prelude::App) {
        app.add_systems(
            bevy::prelude::Update,
            (web::setup_web_midi_on_demand, web::process_web_midi_events).chain(),
        );
    }
}

/// `WebMidiPlugin` struct (on-screen keyboard & touch controller MIDI on Android).
#[cfg(target_os = "android")]
#[derive(Debug)]
pub struct WebMidiPlugin;

#[cfg(target_os = "android")]
impl bevy::prelude::Plugin for WebMidiPlugin {
    fn build(&self, app: &mut bevy::prelude::App) {
        bevy::log::debug!(
            "Android WebMidiPlugin active (on-screen/touch MIDI; world={:?})",
            app.world().id()
        );
    }
}

/// `WebMidiPlugin` struct.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
#[derive(Debug)]
pub struct WebMidiPlugin;

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
impl bevy::prelude::Plugin for WebMidiPlugin {
    fn build(&self, app: &mut bevy::prelude::App) {
        app.add_systems(bevy::prelude::Startup, native::init_native_midi)
            .add_systems(
                bevy::prelude::Update,
                (native::process_native_midi_events, native::update_native_ui),
            );
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod native {
    use std::sync::Mutex;

    use ::audio_engine::data_model::{DefaultVoiceNodeIds, MidiEvent, TimedMidiEvent};
    use bevy::prelude::*;
    use crossbeam_channel::Receiver;
    use midir::{Ignore, MidiInput, MidiInputConnection};

    use super::MidiStatusText;
    use crate::audio::backend::{AudioBackend, AudioCommand};

    /// `NativeMidiReceiver(pub` struct.
    #[derive(Resource)]
    pub struct NativeMidiReceiver(pub Receiver<Vec<u8>>);

    /// `NativeMidiContext` struct.
    #[derive(Resource)]
    pub struct NativeMidiContext {
        // Keep connections alive
        /// The `connections`.
        pub connections: Mutex<Vec<MidiInputConnection<()>>>,
    }

    /// `init_native_midi(mut` function.
    pub fn init_native_midi(mut commands: Commands) {
        let (tx, rx) = crossbeam_channel::unbounded();
        commands.insert_resource(NativeMidiReceiver(rx));

        #[cfg(all(unix, not(target_os = "macos")))]
        let has_display =
            std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        let has_display = true;
        let force_headless = std::env::var_os("TONARACK_HEADLESS").is_some();
        let is_headless = !has_display || force_headless;

        if is_headless {
            debug!("MIDI Initialization skipped in headless mode.");
            return;
        }

        match MidiInput::new("Tona Enumerator") {
            Ok(midi_in_enum) => {
                let connections = connect_midi_ports_with(&midi_in_enum, &tx);
                commands.insert_resource(NativeMidiContext {
                    connections: Mutex::new(connections),
                });
            }
            Err(e) => handle_midi_init_error(e, is_headless),
        }
    }

    fn connect_midi_ports_with(
        midi_in_enum: &MidiInput,
        tx: &crossbeam_channel::Sender<Vec<u8>>,
    ) -> Vec<MidiInputConnection<()>> {
        let ports = midi_in_enum.ports();
        let mut connections = Vec::new();

        info!("Scanning MIDI ports... Found {}", ports.len());

        for (i, p) in ports.iter().enumerate() {
            let name = midi_in_enum.port_name(p).unwrap_or_else(|e| {
                warn!("Failed to get name for MIDI port {i}: {:?}", e);
                format!("Port {i}")
            });
            info!("Connecting to MIDI Port: {}", name);

            match MidiInput::new(&format!("Tona Input {i}")) {
                Ok(mut inner_midi_in) => {
                    inner_midi_in.ignore(Ignore::None);
                    let tx_clone = tx.clone();

                    let conn_res = inner_midi_in.connect(
                        p,
                        &name,
                        move |_, message, ()| {
                            if let Err(e) = tx_clone.send(message.to_vec()) {
                                bevy::log::error!("Failed to send MIDI message: {:?}", e);
                            }
                        },
                        (),
                    );

                    match conn_res {
                        Ok(conn) => connections.push(conn),
                        Err(e) => error!("Failed to connect to {}: {:?}", name, e),
                    }
                }
                Err(e) => error!("Failed to create MidiInput for {}: {:?}", name, e),
            }
        }

        connections
    }

    fn handle_midi_init_error(e: midir::InitError, is_headless: bool) {
        if is_headless {
            debug!(
                "MIDI Initialization skipped (headless environment): {:?}",
                e
            );
        } else {
            let error_msg = format!("{e:?}");
            if error_msg.contains("InitError") {
                warn!(
                    "MIDI Initialization failed with InitError. On Linux, this usually means the ALSA sequencer is unavailable or permissions are restricted. Ensure you are in the 'audio' group or have access to /dev/snd/seq. Error: {:?}",
                    e
                );
            } else {
                error!("MIDI Initialization failed: {:?}", e);
            }
        }
    }

    /// `update_native_ui` function.
    pub fn update_native_ui(
        mut query: Query<&mut Text, With<MidiStatusText>>,
        added_query: Query<(), Added<MidiStatusText>>,
        context: Option<Res<NativeMidiContext>>,
    ) {
        if let Some(ctx) = context
            && (ctx.is_changed() || !added_query.is_empty())
            && let Ok(connections) = ctx.connections.lock()
        {
            for mut text in &mut query {
                **text = format!("Native MIDI Active\n{} Ports Connected", connections.len());
            }
        }
    }

    const DEFAULT_BPM: f64 = 120.0;
    const MIN_RETRO_CAPTURE_BYTES: usize = 3;

    /// `process_native_midi_events` function.
    pub fn process_native_midi_events(
        receiver: Option<Res<NativeMidiReceiver>>,
        backend: Option<Res<AudioBackend>>,
        node_ids: Option<Res<DefaultVoiceNodeIds>>,
        state: Option<Res<crate::core::state::TonaRackState>>,
        transport: Option<Res<crate::audio::music::Transport>>,
        (mut midi_cc_writer, mut midi_note_writer, mut midi_event_writer): (
            MessageWriter<crate::audio::midi_mapping::MidiCcMessage>,
            MessageWriter<crate::audio::midi_mapping::MidiNoteMessage>,
            MessageWriter<crate::audio::midi_mapping::MidiEventMessage>,
        ),
    ) {
        let Some(receiver) = receiver else { return };
        let Some(backend) = backend else { return };
        if node_ids.is_none() && state.is_none() {
            return;
        }

        let mut events_to_send = Vec::new();
        let retro_buffer = audio_engine::events::get_retro_midi_buffer();

        let (current_beat, current_bpm) = transport
            .as_ref()
            .map_or((0.0, DEFAULT_BPM), |t| (t.position_beats, f64::from(t.bpm)));

        while let Ok(data) = receiver.0.try_recv() {
            if let Some(event) = parse_midi(&data) {
                push_retro_capture(&data, &retro_buffer, current_beat, current_bpm);
                events_to_send.push(TimedMidiEvent { timing: 0, event });
                midi_event_writer.write(crate::audio::midi_mapping::MidiEventMessage { event });
                dispatch_midi_event(event, &mut midi_cc_writer, &mut midi_note_writer);
            }
        }

        if !events_to_send.is_empty() {
            let mut sent_any = false;
            if let Some(st) = state.as_deref() {
                for (&uuid, node_data) in &st.nodes {
                    if matches!(node_data.state.module_name(), "Midi Input" | "MidiInput") {
                        sent_any = true;
                        if let Err(e) = backend.command_sender.try_send(AudioCommand::InjectMidi(
                            audio_engine::graph::NodeId(uuid),
                            events_to_send.clone(),
                        )) {
                            error!("Failed to inject MIDI events: {:?}", e);
                        }
                    }
                }
            }
            if !sent_any
                && let Some(default_ids) = node_ids.as_deref()
                && let Err(e) = backend
                    .command_sender
                    .try_send(AudioCommand::InjectMidi(default_ids.midi, events_to_send))
            {
                error!("Failed to inject MIDI events: {:?}", e);
            }
        }
    }

    fn push_retro_capture(
        data: &[u8],
        retro_buffer: &audio_engine::events::RetrospectiveMidiBuffer,
        current_beat: f64,
        current_bpm: f64,
    ) {
        if data.len() >= MIN_RETRO_CAPTURE_BYTES {
            let mut raw = [0u8; 3];
            raw.copy_from_slice(&data[0..3]);
            retro_buffer
                .events
                .force_push(audio_engine::events::CapturedMidiEvent {
                    raw,
                    system_timestamp_micros: 0,
                    known_transport_beat: current_beat,
                    bpm_at_time: current_bpm as f32,
                });
        }
    }

    fn dispatch_midi_event(
        event: MidiEvent,
        midi_cc_writer: &mut MessageWriter<crate::audio::midi_mapping::MidiCcMessage>,
        midi_note_writer: &mut MessageWriter<crate::audio::midi_mapping::MidiNoteMessage>,
    ) {
        match event {
            MidiEvent::ControlChange {
                channel,
                controller,
                value,
            } => {
                midi_cc_writer.write(crate::audio::midi_mapping::MidiCcMessage {
                    channel,
                    controller,
                    value,
                });
            }
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } => {
                midi_note_writer.write(crate::audio::midi_mapping::MidiNoteMessage {
                    channel,
                    note,
                    velocity,
                    is_on: true,
                });
            }
            MidiEvent::NoteOff { channel, note, .. } => {
                midi_note_writer.write(crate::audio::midi_mapping::MidiNoteMessage {
                    channel,
                    note,
                    velocity: 0.0,
                    is_on: false,
                });
            }
            _ => {}
        }
    }

    fn parse_midi(data: &[u8]) -> Option<MidiEvent> {
        if data.is_empty() {
            return None;
        }
        let status = data[0];
        if status < 0x80 {
            return None;
        }

        let channel = status & 0x0F;
        let cmd = status & 0xF0;

        let norm = |v: u8| f32::from(v) / 127.0;

        match cmd {
            0x80 => Some(MidiEvent::NoteOff {
                channel,
                note: *data.get(1).unwrap_or(&0),
                velocity: 0.0,
            }),
            0x90 => {
                let note = *data.get(1).unwrap_or(&0);
                let vel = *data.get(2).unwrap_or(&0);
                if vel == 0 {
                    Some(MidiEvent::NoteOff {
                        channel,
                        note,
                        velocity: 0.0,
                    })
                } else {
                    Some(MidiEvent::NoteOn {
                        channel,
                        note,
                        velocity: norm(vel),
                    })
                }
            }
            0xB0 => Some(MidiEvent::ControlChange {
                channel,
                controller: *data.get(1).unwrap_or(&0),
                value: norm(*data.get(2).unwrap_or(&0)),
            }),
            0xE0 => {
                let lsb = u16::from(*data.get(1).unwrap_or(&0));
                let msb = u16::from(*data.get(2).unwrap_or(&0));
                let val = f32::from((msb << 7) | lsb);
                let normalized_bend = (val - 8192.0) / 8192.0;
                Some(MidiEvent::PitchBend {
                    channel,
                    value: normalized_bend,
                })
            }
            0xA0 => Some(MidiEvent::PolyPressure {
                channel,
                note: *data.get(1).unwrap_or(&0),
                pressure: norm(*data.get(2).unwrap_or(&0)),
            }),
            0xD0 => Some(MidiEvent::ChannelPressure {
                channel,
                pressure: norm(*data.get(1).unwrap_or(&0)),
            }),
            _ => None,
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use bevy::prelude::*;
    use wasm_bindgen::{JsCast, prelude::*};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{MidiAccess, MidiInputMap, MidiMessageEvent, MidiOptions};

    /// `WebMidiReceiver(pub` struct.
    #[derive(Resource)]
    pub struct WebMidiReceiver(pub crossbeam_channel::Receiver<(f64, Vec<u8>)>);

    /// Lazily initializes WebMIDI once when a `"Midi Input"` / `"MidiInput"` node exists in the graph.
    pub fn setup_web_midi_on_demand(
        mut commands: Commands,
        mut initialized: Local<bool>,
        status_query: Query<(), With<super::MidiStatusText>>,
        module_query: Query<&crate::core::module::ModuleTypeComponent>,
        tonarack_state: Option<Res<crate::core::state::TonaRackState>>,
    ) {
        if *initialized {
            return;
        }
        let has_midi_node = !status_query.is_empty()
            || module_query
                .iter()
                .any(|mt| mt.0 == "Midi Input" || mt.0 == "MidiInput")
            || tonarack_state.as_deref().is_some_and(|st| {
                st.nodes
                    .values()
                    .any(|nd| matches!(nd.state.module_name(), "Midi Input" | "MidiInput"))
            });
        if !has_midi_node {
            return;
        }
        *initialized = true;
        setup_web_midi(&mut commands);
    }

    /// Requests standard (non-SysEx) WebMIDI access and binds input listeners.
    pub fn setup_web_midi(commands: &mut Commands) {
        let (tx, rx) = crossbeam_channel::unbounded();
        commands.insert_resource(WebMidiReceiver(rx));

        info!("Requesting Web MIDI access...");

        wasm_bindgen_futures::spawn_local(async move {
            let Some(window) = web_sys::window() else {
                error!("web_sys::window() returned None");
                return;
            };
            let navigator = window.navigator();

            let has_midi_fn =
                match js_sys::Reflect::get(&navigator, &JsValue::from_str("requestMIDIAccess")) {
                    Ok(v) => v.is_function(),
                    Err(js_err) => {
                        debug!("Reflect::get(navigator, 'requestMIDIAccess') failed: {js_err:?}");
                        false
                    }
                };
            if !has_midi_fn {
                debug!(
                    "Web MIDI API (navigator.requestMIDIAccess) unavailable in this browser context"
                );
                return;
            }

            let options = MidiOptions::new();
            let promise = match navigator.request_midi_access_with_options(&options) {
                Ok(p) => p,
                Err(e) => {
                    debug!("Failed to request MIDI access: {:?}", e);
                    return;
                }
            };

            let result = JsFuture::from(promise).await;
            match result {
                Ok(access_val) => {
                    info!("MIDI Access granted!");
                    let access: MidiAccess = access_val.into();

                    let listener = Closure::<dyn FnMut(_)>::new(move |event: MidiMessageEvent| {
                        match event.data() {
                            Ok(data) => {
                                let timestamp = event.time_stamp();
                                if let Err(e) = tx.send((timestamp, data)) {
                                    bevy::log::error!("Failed to send Web MIDI message: {:?}", e);
                                }
                            }
                            Err(e) => {
                                bevy::log::debug!(
                                    "Skipping Web MIDI message without data payload: {:?}",
                                    e
                                );
                            }
                        }
                    });

                    let listener_ref = listener
                        .as_ref()
                        .unchecked_ref::<js_sys::Function>()
                        .clone();
                    let for_each_cb = Closure::<dyn FnMut(JsValue, JsValue, MidiInputMap)>::new(
                        move |value: JsValue, _: JsValue, _: MidiInputMap| match value
                            .dyn_into::<web_sys::MidiInput>(
                        ) {
                            Ok(input) => {
                                info!("Attaching MIDI listener to: {:?}", input.name());
                                input.set_onmidimessage(Some(&listener_ref));
                            }
                            Err(val) => {
                                debug!("Skipping non-MidiInput entry in MidiInputMap: {:?}", val);
                            }
                        },
                    );

                    let inputs = access.inputs();
                    if let Err(e) = inputs.for_each(for_each_cb.as_ref().unchecked_ref()) {
                        error!("Failed to iterate MIDI inputs: {:?}", e);
                    }

                    listener.forget();
                    for_each_cb.forget();
                }
                Err(e) => {
                    debug!("MIDI Access not granted: {:?}", e);
                }
            }
        });
    }

    use ::audio_engine::data_model::{DefaultVoiceNodeIds, MidiEvent, TimedMidiEvent};

    use crate::audio::backend::{AudioBackend, AudioCommand};

    /// `process_web_midi_events` function.
    pub fn process_web_midi_events(
        receiver: Option<Res<WebMidiReceiver>>,
        backend: Option<Res<AudioBackend>>,
        node_ids: Option<Res<DefaultVoiceNodeIds>>,
        state: Option<Res<crate::core::state::TonaRackState>>,
        transport: Option<Res<crate::audio::music::Transport>>,
        (mut midi_cc_writer, mut midi_note_writer, mut midi_event_writer): (
            MessageWriter<crate::audio::midi_mapping::MidiCcMessage>,
            MessageWriter<crate::audio::midi_mapping::MidiNoteMessage>,
            MessageWriter<crate::audio::midi_mapping::MidiEventMessage>,
        ),
    ) {
        const MS_TO_MICROS: f64 = 1_000.0;
        let Some(receiver) = receiver else {
            return;
        };
        let Some(backend) = backend else {
            return;
        };
        if node_ids.is_none() && state.is_none() {
            return;
        }

        let mut events_to_send = Vec::new();
        let retro_buffer = audio_engine::events::get_retro_midi_buffer();

        let (current_beat, current_bpm) = if let Some(t) = &transport {
            (t.position_beats, t.bpm)
        } else {
            (0.0, 120.0)
        };

        while let Ok((timestamp, data)) = receiver.0.try_recv() {
            if let Some(event) = parse_midi(&data) {
                if data.len() >= 3 {
                    let mut raw = [0u8; 3];
                    raw.copy_from_slice(&data[0..3]);
                    let micros = if timestamp.is_finite() && timestamp >= 0.0 {
                        (timestamp * MS_TO_MICROS) as u64
                    } else {
                        0
                    };
                    let captured = audio_engine::events::CapturedMidiEvent {
                        raw,
                        system_timestamp_micros: micros,
                        known_transport_beat: current_beat,
                        bpm_at_time: current_bpm,
                    };
                    retro_buffer.events.force_push(captured);
                }

                events_to_send.push(TimedMidiEvent { timing: 0, event });
                midi_event_writer.write(crate::audio::midi_mapping::MidiEventMessage { event });
                match event {
                    MidiEvent::ControlChange {
                        channel,
                        controller,
                        value,
                    } => {
                        midi_cc_writer.write(crate::audio::midi_mapping::MidiCcMessage {
                            channel,
                            controller,
                            value,
                        });
                    }
                    MidiEvent::NoteOn {
                        channel,
                        note,
                        velocity,
                    } => {
                        midi_note_writer.write(crate::audio::midi_mapping::MidiNoteMessage {
                            channel,
                            note,
                            velocity,
                            is_on: velocity > 0.0,
                        });
                    }
                    MidiEvent::NoteOff {
                        channel,
                        note,
                        velocity,
                    } => {
                        midi_note_writer.write(crate::audio::midi_mapping::MidiNoteMessage {
                            channel,
                            note,
                            velocity,
                            is_on: false,
                        });
                    }
                    _ => {}
                }
            }
        }

        if !events_to_send.is_empty() {
            let mut sent_any = false;
            if let Some(st) = state.as_deref() {
                for (&uuid, node_data) in &st.nodes {
                    if matches!(node_data.state.module_name(), "Midi Input" | "MidiInput") {
                        sent_any = true;
                        if let Err(e) = backend.command_sender.try_send(AudioCommand::InjectMidi(
                            audio_engine::graph::NodeId(uuid),
                            events_to_send.clone(),
                        )) {
                            bevy::log::error!("Failed to inject MIDI events: {:?}", e);
                        }
                    }
                }
            }
            if !sent_any
                && let Some(default_ids) = node_ids.as_deref()
                && let Err(e) = backend
                    .command_sender
                    .try_send(AudioCommand::InjectMidi(default_ids.midi, events_to_send))
            {
                bevy::log::error!("Failed to inject MIDI events: {:?}", e);
            }
        }
    }

    fn parse_midi(data: &[u8]) -> Option<MidiEvent> {
        if data.is_empty() {
            return None;
        }
        // Simple manually parsing for common events
        let status = data[0];
        if status < 0x80 {
            return None;
        } // Running status not supported here yet?

        let channel = status & 0x0F;
        let cmd = status & 0xF0;

        let norm = |v: u8| f32::from(v) / 127.0;

        match cmd {
            0x80 => Some(MidiEvent::NoteOff {
                channel,
                note: *data.get(1).unwrap_or(&0),
                velocity: 0.0,
            }),
            0x90 => {
                let note = *data.get(1).unwrap_or(&0);
                let vel = *data.get(2).unwrap_or(&0);
                if vel == 0 {
                    Some(MidiEvent::NoteOff {
                        channel,
                        note,
                        velocity: 0.0,
                    })
                } else {
                    Some(MidiEvent::NoteOn {
                        channel,
                        note,
                        velocity: norm(vel),
                    })
                }
            }
            0xB0 => Some(MidiEvent::ControlChange {
                channel,
                controller: *data.get(1).unwrap_or(&0),
                value: norm(*data.get(2).unwrap_or(&0)),
            }),
            0xE0 => {
                let lsb = u16::from(*data.get(1).unwrap_or(&0));
                let msb = u16::from(*data.get(2).unwrap_or(&0));
                let val = f32::from((msb << 7) | lsb);
                // Center 8192
                let normalized_bend = (val - 8192.0) / 8192.0;
                Some(MidiEvent::PitchBend {
                    channel,
                    value: normalized_bend,
                })
            }
            0xA0 => Some(MidiEvent::PolyPressure {
                channel,
                note: *data.get(1).unwrap_or(&0),
                pressure: norm(*data.get(2).unwrap_or(&0)),
            }),
            0xD0 => Some(MidiEvent::ChannelPressure {
                channel,
                pressure: norm(*data.get(1).unwrap_or(&0)),
            }),
            _ => None,
        }
    }
}
