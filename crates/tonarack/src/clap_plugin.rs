use std::fmt;

use clack_extensions::{
    audio_ports::{
        AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPorts,
        PluginAudioPortsImpl,
    },
    gui::{GuiSize, PluginGui, PluginGuiImpl},
    note_ports::{NoteDialect, NotePortInfoWriter, PluginNotePorts, PluginNotePortsImpl},
};
// Explicitly import handles
use clack_plugin::host::{HostAudioProcessorHandle, HostMainThreadHandle, HostSharedHandle};
use clack_plugin::{
    entry::DefaultPluginFactory,
    events::{
        Match,
        event_types::{NoteOffEvent, NoteOnEvent},
    },
    plugin::Plugin as ClackPlugin,
    prelude::*,
    process::PluginAudioConfiguration,
};

use crate::{
    audio::{backend::AudioThreadState, graph::NodeId},
    core::data_model::{MidiEvent, TimedMidiEvent},
    modules::midi_input::MidiInputNode,
};

/// Default width for the plugin GUI window.
const DEFAULT_GUI_WIDTH: u32 = 800;
/// Default height for the plugin GUI window.
const DEFAULT_GUI_HEIGHT: u32 = 600;
/// Default number of audio ports (input and output).
const DEFAULT_AUDIO_PORT_COUNT: u32 = 2;
/// Default capacity for the command queue.
const DEFAULT_COMMAND_QUEUE_CAPACITY: usize = 4096;

/// The `TonaRack` CLAP Plugin Factory / Marker
#[derive(Debug)]
pub struct TonaRackClapPlugin;

/// Main Thread State (holds Bevy handle/receivers)
pub struct TonaRackMainThread<'a> {
    audio_state: Option<AudioThreadState>,
    command_rx: Option<audio_engine::queues::CommandQueue>,
    host: HostMainThreadHandle<'a>,
    midi_ports: Vec<NodeId>,
    loaded_state: Option<crate::audio::persistence::ExportGraphData>,
}

impl fmt::Debug for TonaRackMainThread<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            audio_state,
            command_rx,
            host,
            midi_ports,
            loaded_state,
        } = self;
        f.debug_struct("TonaRackMainThread")
            .field("audio_state", audio_state)
            .field("command_rx", command_rx)
            .field("host", &core::ptr::from_ref(host))
            .field("midi_ports", midi_ports)
            .field("has_loaded_state", &loaded_state.is_some())
            .finish()
    }
}

impl<'a> PluginMainThread<'a, ()> for TonaRackMainThread<'a> {
    fn on_main_thread(&mut self) {}
}

impl PluginNotePortsImpl for TonaRackMainThread<'_> {
    fn count(&mut self, is_input: bool) -> u32 {
        if !is_input {
            return 0;
        }
        if self.midi_ports.is_empty() {
            1
        } else {
            self.midi_ports.len() as u32
        }
    }

    fn get(&mut self, index: u32, is_input: bool, writer: &mut NotePortInfoWriter) {
        if !is_input {
            return;
        }

        if self.midi_ports.is_empty() {
            let name = c"Omni MIDI";
            // Use 0-th descriptor for Omni
            if index == 0 {
                let info = clack_extensions::note_ports::NotePortInfo {
                    id: clack_plugin::utils::ClapId::new(0), // Port 0
                    name: name.to_bytes(),
                    supported_dialects: clack_extensions::note_ports::NoteDialects::CLAP
                        | clack_extensions::note_ports::NoteDialects::MIDI,
                    preferred_dialect: Some(NoteDialect::Clap),
                };
                writer.set(&info);
            }
            return;
        }

        if (index as usize) < self.midi_ports.len() {
            let name_str = format!("MIDI Input {}", index + 1);
            // NOLINT: name_str is a formatted ASCII string that never contains a NUL byte, so CString::new cannot fail here
            if let Ok(c_name) = std::ffi::CString::new(name_str) {
                let info = clack_extensions::note_ports::NotePortInfo {
                    id: clack_plugin::utils::ClapId::new(index),
                    name: c_name.as_bytes(),
                    supported_dialects: clack_extensions::note_ports::NoteDialects::CLAP
                        | clack_extensions::note_ports::NoteDialects::MIDI,
                    preferred_dialect: Some(NoteDialect::Clap),
                };
                writer.set(&info);
            }
        }
    }
}

impl PluginGuiImpl for TonaRackMainThread<'_> {
    fn is_api_supported(&mut self, config: clack_extensions::gui::GuiConfiguration<'_>) -> bool {
        if std::env::var("TONARACK_TEST_FLOATING_GUI").is_ok() {
            return config.is_floating;
        }
        true
    }
    fn get_preferred_api(&mut self) -> Option<clack_extensions::gui::GuiConfiguration<'static>> {
        None
    }
    fn create(
        &mut self,
        _: clack_extensions::gui::GuiConfiguration<'_>,
    ) -> Result<(), clack_plugin::plugin::PluginError> {
        Ok(())
    }
    fn destroy(&mut self) {}
    fn set_scale(&mut self, _: f64) -> Result<(), clack_plugin::plugin::PluginError> {
        Ok(())
    }
    fn get_size(&mut self) -> Option<GuiSize> {
        Some(GuiSize {
            width: DEFAULT_GUI_WIDTH,
            height: DEFAULT_GUI_HEIGHT,
        })
    }
    fn can_resize(&mut self) -> bool {
        false
    }
    fn get_resize_hints(&mut self) -> Option<clack_extensions::gui::GuiResizeHints> {
        None
    }
    fn adjust_size(&mut self, size: GuiSize) -> Option<GuiSize> {
        Some(size)
    }
    fn set_size(&mut self, _: GuiSize) -> Result<(), clack_plugin::plugin::PluginError> {
        Ok(())
    }
    fn set_parent(
        &mut self,
        _: clack_extensions::gui::Window<'_>,
    ) -> Result<(), clack_plugin::plugin::PluginError> {
        Ok(())
    }
    fn set_transient(
        &mut self,
        _: clack_extensions::gui::Window<'_>,
    ) -> Result<(), clack_plugin::plugin::PluginError> {
        Ok(())
    }
    fn suggest_title(&mut self, _: &str) {}
    fn show(&mut self) -> Result<(), clack_plugin::plugin::PluginError> {
        Ok(())
    }
    fn hide(&mut self) -> Result<(), clack_plugin::plugin::PluginError> {
        Ok(())
    }
}

impl PluginAudioPortsImpl for TonaRackMainThread<'_> {
    fn count(&mut self, _: bool) -> u32 {
        DEFAULT_AUDIO_PORT_COUNT // 2 inputs (Main, Sidechain), 2 outputs (Main, Aux)
    }

    fn get(&mut self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        if is_input {
            if index == 0 {
                writer.set(&AudioPortInfo {
                    id: clack_plugin::utils::ClapId::new(0),
                    name: b"Main Input",
                    channel_count: 2,
                    flags: AudioPortFlags::IS_MAIN,
                    port_type: Some(AudioPortType::STEREO),
                    in_place_pair: None,
                });
            } else if index == 1 {
                writer.set(&AudioPortInfo {
                    id: clack_plugin::utils::ClapId::new(1),
                    name: b"Sidechain",
                    channel_count: 1, // Mono sidechain
                    flags: AudioPortFlags::empty(),
                    port_type: Some(AudioPortType::MONO),
                    in_place_pair: None,
                });
            }
        } else {
            if index == 0 {
                writer.set(&AudioPortInfo {
                    id: clack_plugin::utils::ClapId::new(2),
                    name: b"Main Output",
                    channel_count: 2,
                    flags: AudioPortFlags::IS_MAIN,
                    port_type: Some(AudioPortType::STEREO),
                    in_place_pair: None,
                });
            } else if index == 1 {
                writer.set(&AudioPortInfo {
                    id: clack_plugin::utils::ClapId::new(3),
                    name: b"Aux Output",
                    channel_count: 2,
                    flags: AudioPortFlags::empty(),
                    port_type: Some(AudioPortType::STEREO),
                    in_place_pair: None,
                });
            }
        }
    }
}

impl clack_extensions::state::PluginStateImpl for TonaRackMainThread<'_> {
    fn save(
        &mut self,
        output: &mut clack_plugin::stream::OutputStream,
    ) -> Result<(), clack_plugin::plugin::PluginError> {
        use std::io::Write;
        let snapshot = match &self.loaded_state {
            Some(existing) => serialize_export_state(existing)?,
            None => serialize_export_state(&crate::audio::persistence::ExportGraphData::default())?,
        };
        output.write_all(&snapshot).map_err(|err| {
            bevy::log::error!("TonaRack CLAP: Failed writing plugin state stream: {err:?}");
            clack_plugin::plugin::PluginError::Message("Failed to write state")
        })
    }

    fn load(
        &mut self,
        input: &mut clack_plugin::stream::InputStream,
    ) -> Result<(), clack_plugin::plugin::PluginError> {
        let export_data = deserialize_state(input)?;

        let mut registry = crate::core::module::ModuleRegistry::default();
        crate::register_default_modules(&mut registry);

        let Some(rx) = &self.command_rx else {
            return Err(clack_plugin::plugin::PluginError::Message(
                "Command queue not ready",
            ));
        };

        let (definitions, all_nodes, master_node) = spawn_export_nodes(&export_data, &registry, rx);

        compile_and_send_topology(&all_nodes, &export_data, &definitions, rx)?;

        if let Some(master) = master_node
            && let Err(e) = rx.send(audio_engine::commands::AudioCommand::SetMasterOutput(Some(
                master,
            )))
        {
            bevy::log::error!("TonaRack CLAP: Failed to send SetMasterOutput command: {e:?}");
        }

        self.loaded_state = Some(export_data);
        Ok(())
    }
}

fn serialize_export_state(
    export_data: &crate::audio::persistence::ExportGraphData,
) -> Result<Vec<u8>, clack_plugin::plugin::PluginError> {
    serde_json::to_vec(export_data).map_err(|err| {
        bevy::log::error!("TonaRack CLAP: Failed serializing plugin state JSON: {err:?}");
        clack_plugin::plugin::PluginError::Message("Failed to serialize state")
    })
}

fn deserialize_state(
    input: &mut clack_plugin::stream::InputStream,
) -> Result<crate::audio::persistence::ExportGraphData, clack_plugin::plugin::PluginError> {
    use std::io::Read;
    let mut buf = Vec::new();
    if let Err(err) = input.read_to_end(&mut buf) {
        bevy::log::error!("TonaRack CLAP: Failed reading plugin state stream: {err:?}");
        return Err(clack_plugin::plugin::PluginError::Message(
            "Failed to read state",
        ));
    }
    serde_json::from_slice(&buf).map_err(|e| {
        bevy::log::error!("TonaRack CLAP: Failed to parse state JSON: {:?}", e);
        clack_plugin::plugin::PluginError::Message("Failed to parse state")
    })
}

fn spawn_export_nodes(
    export_data: &crate::audio::persistence::ExportGraphData,
    registry: &crate::core::module::ModuleRegistry,
    rx: &audio_engine::queues::CommandQueue,
) -> (
    Vec<(
        audio_engine::graph::NodeId,
        audio_engine::graph::NodeDefinition,
    )>,
    Vec<audio_engine::graph::NodeId>,
    Option<audio_engine::graph::NodeId>,
) {
    let mut definitions = Vec::new();
    let mut all_nodes = Vec::new();
    let mut master_node = None;

    for node in &export_data.nodes {
        if node.module_name == "Output" {
            master_node = Some(audio_engine::graph::NodeId(node.uuid));
        }
        if let Some(mut graph_node) = registry.spawn_audio_node(&node.module_name) {
            let def = graph_node.definition();
            definitions.push((audio_engine::graph::NodeId(node.uuid), def));
            all_nodes.push(audio_engine::graph::NodeId(node.uuid));

            for (name, value) in &node.parameters {
                graph_node.set_parameter(name, audio_engine::graph::DataValue::Control(*value));
            }

            if let Err(e) = rx.send(audio_engine::commands::AudioCommand::SpawnNode(
                audio_engine::graph::NodeId(node.uuid),
                graph_node,
            )) {
                bevy::log::error!("TonaRack CLAP: Failed to send SpawnNode command: {e:?}");
            }
        }
    }

    (definitions, all_nodes, master_node)
}

fn compile_and_send_topology(
    all_nodes: &[audio_engine::graph::NodeId],
    export_data: &crate::audio::persistence::ExportGraphData,
    definitions: &[(
        audio_engine::graph::NodeId,
        audio_engine::graph::NodeDefinition,
    )],
    rx: &audio_engine::queues::CommandQueue,
) -> Result<(), clack_plugin::plugin::PluginError> {
    let serialized_wires: Vec<audio_engine::persistence::SerializedWire> = export_data
        .wires
        .iter()
        .map(|w| audio_engine::persistence::SerializedWire {
            source_node: audio_engine::graph::NodeId(w.source_node),
            source_port: w.source_port.clone(),
            target_node: audio_engine::graph::NodeId(w.dest_node),
            target_port: w.dest_port.clone(),
        })
        .collect();

    let (wires, layers) = match audio_engine::persistence::compile_topology(
        all_nodes,
        &serialized_wires,
        definitions,
    ) {
        Ok(result) => result,
        Err(e) => {
            bevy::log::error!("TonaRack CLAP: Failed to compile topology: {e:?}");
            return Err(clack_plugin::plugin::PluginError::Message(
                "Failed to compile topology",
            ));
        }
    };

    if let Err(e) = rx.send(audio_engine::commands::AudioCommand::UpdateTopology {
        wires,
        execution_order: layers,
        definitions: definitions.to_vec(),
        modulations: Vec::new(),
    }) {
        bevy::log::error!("TonaRack CLAP: Failed to send UpdateTopology command: {e:?}");
    }

    Ok(())
}

use core::ffi::CStr;

use clack_extensions::params::{
    ParamDisplayWriter, ParamInfoWriter, PluginAudioProcessorParams, PluginMainThreadParams,
};
use clack_plugin::{
    events::io::{InputEvents, OutputEvents},
    utils::ClapId,
};

const TONARACK_CLAP_PARAM_SPECS: [(u32, &[u8], f64, f64, f64); 11] = [
    (0, b"Gain", 0.0, 4.0, 1.0),
    (1, b"Cutoff", 20.0, 20_000.0, 2_200.0),
    (2, b"Resonance", 0.0, 0.95, 0.35),
    (3, b"Pan", -1.0, 1.0, 0.0),
    (4, b"Attack", 0.001, 4.0, 0.008),
    (5, b"Frequency", 20.0, 20_000.0, 440.0),
    (6, b"Volume", 0.0, 4.0, 1.0),
    (7, b"Release", 0.005, 8.0, 0.25),
    (8, b"Detune", 0.0, 1.0, 0.18),
    (9, b"Drive", 0.0, 1.0, 0.20),
    (10, b"Mix", 0.0, 1.0, 1.0),
];

impl PluginMainThreadParams for TonaRackMainThread<'_> {
    fn count(&mut self) -> u32 {
        TONARACK_CLAP_PARAM_SPECS.len() as u32
    }
    fn get_info(&mut self, param_index: u32, info: &mut ParamInfoWriter) {
        if let Some(&(id, name, min_value, max_value, default_value)) =
            TONARACK_CLAP_PARAM_SPECS.get(param_index as usize)
        {
            info.set(&clack_extensions::params::ParamInfo {
                id: ClapId::new(id),
                flags: clack_extensions::params::ParamInfoFlags::IS_AUTOMATABLE
                    | clack_extensions::params::ParamInfoFlags::IS_MODULATABLE,
                cookie: clack_plugin::utils::Cookie::empty(),
                name,
                module: b"Synth",
                min_value,
                max_value,
                default_value,
            });
        }
    }
    fn get_value(&mut self, param_id: ClapId) -> Option<f64> {
        let raw_id = u32::from(param_id);
        TONARACK_CLAP_PARAM_SPECS
            .iter()
            .find(|&&(id, ..)| id == raw_id)
            .map(|&(.., default_value)| default_value)
    }
    fn value_to_text(
        &mut self,
        _: ClapId,
        _: f64,
        _: &mut ParamDisplayWriter,
    ) -> core::fmt::Result {
        Ok(())
    }
    fn text_to_value(&mut self, _: ClapId, _: &CStr) -> Option<f64> {
        None
    }
    fn flush(&mut self, _: &InputEvents, _: &mut OutputEvents) {}
}

impl PluginAudioProcessorParams for TonaRackAudioProcessor<'_> {
    fn flush(&mut self, _: &InputEvents, _: &mut OutputEvents) {}
}

impl ClackPlugin for TonaRackClapPlugin {
    type AudioProcessor<'a> = TonaRackAudioProcessor<'a>;
    type Shared<'a> = ();
    type MainThread<'a> = TonaRackMainThread<'a>;

    fn declare_extensions(builder: &mut PluginExtensions<Self>, _: Option<&()>) {
        builder.register::<PluginNotePorts>();
        builder.register::<PluginGui>();
        builder.register::<PluginAudioPorts>();
        builder.register::<clack_extensions::state::PluginState>();
        builder.register::<clack_extensions::params::PluginParams>();
    }
}

impl DefaultPluginFactory for TonaRackClapPlugin {
    fn get_descriptor() -> PluginDescriptor {
        use clack_plugin::plugin::features::{INSTRUMENT, STEREO, SYNTHESIZER};
        PluginDescriptor::new("dev.tona.tonarack", "TonaRack")
            .with_vendor("Tona")
            .with_url("https://tona.studio")
            .with_manual_url("https://tona.studio/manual")
            .with_support_url("https://tona.studio/support")
            .with_version("0.1.0")
            .with_description("Modular synthesizer and audio plugin")
            .with_features([INSTRUMENT, SYNTHESIZER, STEREO])
    }

    fn new_shared(_: HostSharedHandle<'_>) -> Result<Self::Shared<'static>, PluginError> {
        Ok(())
    }

    fn new_main_thread<'a>(
        host: HostMainThreadHandle<'a>,
        (): &'a Self::Shared<'a>,
    ) -> Result<Self::MainThread<'a>, PluginError> {
        bevy::log::info!("TonaRack CLAP: Initializing synchronous audio state (Bevy Bypassed)");

        let command_queue =
            audio_engine::queues::CommandQueue::with_capacity(DEFAULT_COMMAND_QUEUE_CAPACITY);
        let rx = command_queue;

        let mut state = AudioThreadState::new(2, 44100.0);

        let status_queue = std::sync::Arc::new(audio_engine::queues::StatusQueue::new());
        state.status_queue = Some(status_queue);

        let undo_queue = std::sync::Arc::new(audio_engine::queues::UndoQueue::new());
        state.undo_queue = Some(undo_queue);

        let arranger_gc_queue = std::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256));
        state.arranger_gc_queue = Some(arranger_gc_queue);

        let custom_msg_gc_queue = std::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256));
        state.custom_msg_gc_queue = Some(custom_msg_gc_queue);

        let node_gc_queue = std::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256));
        state.node_gc_queue = Some(node_gc_queue);

        Ok(TonaRackMainThread {
            audio_state: Some(state),
            command_rx: Some(rx),
            host,
            midi_ports: Vec::new(),
            loaded_state: None,
        })
    }
}

const MAX_CLAP_SYNTH_VOICES: usize = 8;

#[inline]
fn bandlimited_saw_clap(phase: f32, dt: f32) -> f32 {
    (2.0 * phase - 1.0) - audio_engine::dsp::blep::two_point_bipolar_blep(phase, dt)
}

#[derive(Debug, Clone, Copy)]
struct ClapSynthPatch {
    cutoff_hz: f32,
    resonance: f32,
    detune: f32,
    drive: f32,
    attack_sec: f32,
    release_sec: f32,
    mix: f32,
    gain: f32,
}

impl Default for ClapSynthPatch {
    fn default() -> Self {
        Self {
            cutoff_hz: 2200.0,
            resonance: 0.35,
            detune: 0.18,
            drive: 0.20,
            attack_sec: 0.008,
            release_sec: 0.25,
            mix: 1.0,
            gain: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct ClapSynthVoice {
    active: bool,
    releasing: bool,
    note: u8,
    freq: f32,
    velocity: f32,
    env: f32,
    phase1: f32,
    phase2: f32,
    phase3: f32,
    sub_phase: f32,
    svf_ic1eq_l: f32,
    svf_ic2eq_l: f32,
    svf_ic1eq_r: f32,
    svf_ic2eq_r: f32,
    svf_ic1eq_b_l: f32,
    svf_ic2eq_b_l: f32,
    svf_ic1eq_b_r: f32,
    svf_ic2eq_b_r: f32,
}

impl ClapSynthVoice {
    fn note_on(&mut self, note: u8, velocity: f32) {
        let norm_vel = if velocity > 1.0 {
            (velocity / 127.0).clamp(0.0, 1.0)
        } else {
            velocity.clamp(0.0, 1.0)
        };
        if norm_vel <= 0.0 {
            self.note_off();
            return;
        }
        self.active = true;
        self.releasing = false;
        self.note = note;
        self.freq = 440.0 * 2.0_f32.powf((f32::from(note) - 69.0) / 12.0);
        self.velocity = norm_vel;
    }

    const fn note_off(&mut self) {
        if self.active {
            self.releasing = true;
        }
    }

    fn next_stereo_sample(&mut self, sample_rate: f32, patch: &ClapSynthPatch) -> (f32, f32) {
        if !self.active {
            return (0.0, 0.0);
        }
        let sr = sample_rate.max(8_000.0);
        if self.releasing {
            let rel_step = 1.0 / (patch.release_sec.clamp(0.01, 4.0) * sr);
            self.env = (self.env - rel_step).max(0.0);
            if self.env <= 1e-5 {
                self.active = false;
                self.releasing = false;
                return (0.0, 0.0);
            }
        } else {
            let att_step = 1.0 / (patch.attack_sec.clamp(0.001, 2.0) * sr);
            self.env = (self.env + att_step).min(0.85);
        }

        let spread = 0.001 + patch.detune.clamp(0.0, 1.0) * 0.018;
        let inc1 = (self.freq / sr).clamp(0.0, 0.45);
        let inc2 = ((self.freq * (1.0 + spread)) / sr).clamp(0.0, 0.45);
        let inc3 = ((self.freq * (1.0 - spread * 0.85)) / sr).clamp(0.0, 0.45);
        let inc_sub = ((self.freq * 0.5) / sr).clamp(0.0, 0.45);

        self.phase1 = (self.phase1 + inc1).fract();
        self.phase2 = (self.phase2 + inc2).fract();
        self.phase3 = (self.phase3 + inc3).fract();
        self.sub_phase = (self.sub_phase + inc_sub).fract();

        let saw1 = bandlimited_saw_clap(self.phase1, inc1);
        let saw2 = bandlimited_saw_clap(self.phase2, inc2);
        let saw3 = bandlimited_saw_clap(self.phase3, inc3);
        let sub = (self.sub_phase * core::f32::consts::TAU).sin();

        let raw_l = 0.48 * saw1 + 0.36 * saw2 + 0.16 * saw3 + 0.18 * sub;
        let raw_r = 0.16 * saw1 + 0.36 * saw2 + 0.48 * saw3 + 0.18 * sub;

        let drv = 1.0 + patch.drive.clamp(0.0, 1.0) * 5.0;
        let drive_amt = patch.drive.clamp(0.0, 1.0);
        let driven_l = (raw_l * drv + 0.24 * drive_amt * (raw_l * drv * 3.5).sin()).tanh();
        let driven_r = (raw_r * drv + 0.24 * drive_amt * (raw_r * drv * 3.5).sin()).tanh();

        let fc = patch.cutoff_hz.clamp(40.0, 0.45 * sr);
        let g = (core::f32::consts::PI * fc / sr).tan();
        let k = 2.0 - 1.85 * patch.resonance.clamp(0.0, 0.95);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let bright_boost = ((fc - 2000.0) / 5000.0).clamp(0.0, 1.0);

        let v3_l = driven_l - self.svf_ic2eq_l;
        let v1_l = a1 * self.svf_ic1eq_l + a2 * v3_l;
        let v2_l = self.svf_ic2eq_l + a2 * self.svf_ic1eq_l + a3 * v3_l;
        let hp_l = driven_l - k * v1_l - v2_l;
        self.svf_ic1eq_l = 2.0 * v1_l - self.svf_ic1eq_l;
        self.svf_ic2eq_l = 2.0 * v2_l - self.svf_ic2eq_l;

        let v3_b_l = v2_l - self.svf_ic2eq_b_l;
        let v1_b_l = a1 * self.svf_ic1eq_b_l + a2 * v3_b_l;
        let v2_b_l = self.svf_ic2eq_b_l + a2 * self.svf_ic1eq_b_l + a3 * v3_b_l;
        self.svf_ic1eq_b_l = 2.0 * v1_b_l - self.svf_ic1eq_b_l;
        self.svf_ic2eq_b_l = 2.0 * v2_b_l - self.svf_ic2eq_b_l;

        let v3_r = driven_r - self.svf_ic2eq_r;
        let v1_r = a1 * self.svf_ic1eq_r + a2 * v3_r;
        let v2_r = self.svf_ic2eq_r + a2 * self.svf_ic1eq_r + a3 * v3_r;
        let hp_r = driven_r - k * v1_r - v2_r;
        self.svf_ic1eq_r = 2.0 * v1_r - self.svf_ic1eq_r;
        self.svf_ic2eq_r = 2.0 * v2_r - self.svf_ic2eq_r;

        let v3_b_r = v2_r - self.svf_ic2eq_b_r;
        let v1_b_r = a1 * self.svf_ic1eq_b_r + a2 * v3_b_r;
        let v2_b_r = self.svf_ic2eq_b_r + a2 * self.svf_ic1eq_b_r + a3 * v3_b_r;
        self.svf_ic1eq_b_r = 2.0 * v1_b_r - self.svf_ic1eq_b_r;
        self.svf_ic2eq_b_r = 2.0 * v2_b_r - self.svf_ic2eq_b_r;

        let shaped_l = v2_b_l + bright_boost * 0.70 * hp_l;
        let shaped_r = v2_b_r + bright_boost * 0.70 * hp_r;
        let mix = patch.mix.clamp(0.0, 1.0);
        let amp = self.env * self.velocity * 0.26 * patch.gain.clamp(0.0, 4.0);
        (
            (raw_l * (1.0 - mix) + shaped_l * mix) * amp,
            (raw_r * (1.0 - mix) + shaped_r * mix) * amp,
        )
    }
}

#[derive(Debug)]
pub struct TonaRackAudioProcessor<'a> {
    marker: std::marker::PhantomData<&'a ()>,
    state: Option<AudioThreadState>,
    rx: Option<audio_engine::queues::CommandQueue>,
    interleaved_buffer: Vec<f32>,
    input_interleaved_buffer: Vec<f32>,
    midi_targets: Vec<audio_engine::graph::NodeId>,
    midi_scratch: Vec<TimedMidiEvent>,
    voices: [ClapSynthVoice; MAX_CLAP_SYNTH_VOICES],
    patch: ClapSynthPatch,
}

impl TonaRackAudioProcessor<'_> {
    fn update_synth_voices_from_events(&mut self, input_events: &InputEvents) {
        use clack_plugin::events::event_types::ParamValueEvent;
        for event in input_events {
            if let Some(note_on) = event.as_event::<NoteOnEvent>() {
                let Some((k, _)) = extract_key_channel(note_on.key(), note_on.channel()) else {
                    continue;
                };
                let vel = note_on.velocity() as f32;
                if let Some(slot) = self.voices.iter_mut().find(|v| v.active && v.note == k) {
                    slot.note_on(k, vel);
                } else if let Some(slot) = self.voices.iter_mut().find(|v| !v.active) {
                    slot.note_on(k, vel);
                } else {
                    let steal_idx = self
                        .voices
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| {
                            b.releasing
                                .cmp(&a.releasing)
                                .then_with(|| a.env.total_cmp(&b.env))
                        })
                        .map_or(0, |(idx, _)| idx);
                    self.voices[steal_idx].note_on(k, vel);
                }
            } else if let Some(note_off) = event.as_event::<NoteOffEvent>() {
                match note_off.key() {
                    Match::All => {
                        for v in &mut self.voices {
                            if v.active {
                                v.note_off();
                            }
                        }
                    }
                    Match::Specific(_) => {
                        if let Some((k, _)) =
                            extract_key_channel(note_off.key(), note_off.channel())
                        {
                            for v in &mut self.voices {
                                if v.active && v.note == k {
                                    v.note_off();
                                }
                            }
                        }
                    }
                }
            } else if let Some(pval) = event.as_event::<ParamValueEvent>() {
                let val = pval.value() as f32;
                match pval.param_id().map(u32::from) {
                    Some(0 | 6) => self.patch.gain = val.clamp(0.0, 4.0),
                    Some(1 | 5) => {
                        self.patch.cutoff_hz = if val <= 1.0 {
                            40.0 + val.clamp(0.0, 1.0) * 16_000.0
                        } else {
                            val.clamp(20.0, 20_000.0)
                        };
                    }
                    Some(2) => self.patch.resonance = val.clamp(0.0, 0.95),
                    Some(4) => self.patch.attack_sec = val.clamp(0.001, 4.0),
                    Some(7) => self.patch.release_sec = val.clamp(0.005, 8.0),
                    Some(8 | 3) => self.patch.detune = val.clamp(0.0, 1.0),
                    Some(9) => self.patch.drive = val.clamp(0.0, 1.0),
                    Some(10) => self.patch.mix = val.clamp(0.0, 1.0),
                    _ => {}
                }
            }
        }
    }

    fn render_voices_if_silent(
        voices: &mut [ClapSynthVoice; MAX_CLAP_SYNTH_VOICES],
        patch: &ClapSynthPatch,
        buf: &mut [f32],
        frames: usize,
        channel_count: usize,
        sample_rate: f32,
    ) {
        if channel_count == 0
            || !voices.iter().any(|v| v.active)
            || !buf.iter().all(|s| s.abs() < 1e-6)
        {
            return;
        }
        let sr = sample_rate.max(8_000.0);
        for f in 0..frames {
            let mut sum_l = 0.0_f32;
            let mut sum_r = 0.0_f32;
            for v in voices.iter_mut() {
                if v.active {
                    let (l, r) = v.next_stereo_sample(sr, patch);
                    sum_l += l;
                    sum_r += r;
                }
            }
            let base = f * channel_count;
            if channel_count >= 2 && base + 1 < buf.len() {
                buf[base] = sum_l;
                buf[base + 1] = sum_r;
            } else if base < buf.len() {
                buf[base] = f32::midpoint(sum_l, sum_r);
            }
        }
    }
}

impl<'a> PluginAudioProcessor<'a, (), TonaRackMainThread<'a>> for TonaRackAudioProcessor<'a> {
    fn activate(
        _: HostAudioProcessorHandle<'a>,
        main_thread: &mut TonaRackMainThread,
        (): &'a (),
        audio_config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        let command_rx = main_thread.command_rx.clone();

        // Build the processor first. Only take() audio_state on success so it
        // isn't irrecoverably lost if activation is later aborted.
        let audio_state = main_thread.audio_state.take().map(|mut state| {
            state.hot_swap_sample_rate_and_channels(
                audio_config.sample_rate as f32,
                state.hardware_channels.max(2),
            );
            state
        });
        let prealloc = (audio_config.max_frames_count as usize)
            .max(2048)
            .saturating_mul(2);

        Ok(Self {
            marker: std::marker::PhantomData,
            state: audio_state,
            rx: command_rx,
            interleaved_buffer: vec![0.0; prealloc],
            input_interleaved_buffer: vec![0.0; prealloc],
            midi_targets: Vec::with_capacity(32),
            midi_scratch: Vec::with_capacity(64),
            voices: [ClapSynthVoice::default(); MAX_CLAP_SYNTH_VOICES],
            patch: ClapSynthPatch::default(),
        })
    }

    fn deactivate(self, main_thread: &mut TonaRackMainThread) {
        if let Some(state) = self.state {
            main_thread.audio_state = Some(state);
        }
    }

    fn process(
        &mut self,
        process: Process,
        mut audio: Audio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        let frames = audio.frames_count() as usize;
        self.update_synth_voices_from_events(events.input);

        let Some(state) = &mut self.state else {
            return Ok(ProcessStatus::Continue);
        };
        let Some(rx) = &self.rx else {
            return Ok(ProcessStatus::Continue);
        };

        if let Some(transport) = process.transport {
            update_transport(state, *transport);
        }

        collect_midi_targets(state, &mut self.midi_targets);
        parse_midi_events(events.input, &mut self.midi_scratch);
        if !self.midi_scratch.is_empty() && !self.midi_targets.is_empty() {
            for &target_id in &self.midi_targets {
                if let Some((_, existing)) = state
                    .command_scratch
                    .iter_mut()
                    .find(|(id, _)| *id == target_id)
                {
                    existing.extend_from_slice(&self.midi_scratch);
                } else {
                    state
                        .command_scratch
                        .push((target_id, self.midi_scratch.clone()));
                }
            }
        }

        interleave_input(&mut self.input_interleaved_buffer, &audio, frames, state);
        let sr = state.sample_rate as f32;

        if let Some(mut output_port) = audio.output_port(0) {
            let channel_count = output_port.channel_count() as usize;
            // NOLINT: real-time audio callback — an unavailable/non-f32 output port must be skipped silently; logging/allocation is forbidden on the audio thread
            if let Ok(channels) = output_port.channels()
                && let Some(mut output_channels) = channels.into_f32()
            {
                let needed_size = frames * channel_count;
                ensure_buffer_size(&mut self.interleaved_buffer, needed_size);
                state.hardware_channels = channel_count;

                let in_opt = input_slice(&self.input_interleaved_buffer, needed_size);
                state.process(&mut self.interleaved_buffer[..needed_size], in_opt, rx);
                Self::render_voices_if_silent(
                    &mut self.voices,
                    &self.patch,
                    &mut self.interleaved_buffer[..needed_size],
                    frames,
                    channel_count,
                    sr,
                );

                deinterleave_output(
                    &self.interleaved_buffer,
                    &mut output_channels,
                    channel_count,
                );
            }
        } else {
            let needed_size = frames * 2;
            ensure_buffer_size(&mut self.interleaved_buffer, needed_size);
            state.hardware_channels = 2;
            let in_opt = input_slice(&self.input_interleaved_buffer, needed_size);
            state.process(&mut self.interleaved_buffer[..needed_size], in_opt, rx);
            Self::render_voices_if_silent(
                &mut self.voices,
                &self.patch,
                &mut self.interleaved_buffer[..needed_size],
                frames,
                2,
                sr,
            );
        }

        Ok(ProcessStatus::Continue)
    }
}

/// Updates audio thread transport state from CLAP host transport info.
const fn update_transport(
    state: &mut AudioThreadState,
    transport: clack_plugin::events::event_types::TransportEvent,
) {
    use clack_plugin::events::event_types::TransportFlags;
    state.transport.playing = transport.flags.contains(TransportFlags::IS_PLAYING);
    state.transport.recording = transport.flags.contains(TransportFlags::IS_RECORDING);
    state.transport.loop_enabled = transport.flags.contains(TransportFlags::IS_LOOP_ACTIVE);

    if transport.flags.contains(TransportFlags::HAS_TEMPO) {
        state.transport.bpm = transport.tempo as f32;
    }
    if transport.flags.contains(TransportFlags::HAS_BEATS_TIMELINE) {
        state.transport.position = transport.song_pos_beats.to_float();
    }
}

/// Collects node IDs of all MIDI input nodes from the audio state into pre-allocated `targets`.
fn collect_midi_targets(state: &AudioThreadState, targets: &mut Vec<audio_engine::graph::NodeId>) {
    targets.clear();
    for (dense_id, node_opt) in state.nodes.iter().enumerate() {
        if let Some(node) = node_opt
            && node.as_any().is::<MidiInputNode>()
            && dense_id < state.dense_to_id.len()
        {
            targets.push(state.dense_to_id[dense_id]);
        }
    }
}

/// Extracts key and channel from a CLAP note event, returning None if wildcard.
fn extract_key_channel(key: Match<u16>, channel: Match<u16>) -> Option<(u8, u8)> {
    let k = match key {
        // NOLINT: a MIDI key above 255 is malformed; skipping the event via None is correct
        Match::Specific(k) => u8::try_from(k).ok()?,
        Match::All => return None,
    };
    let ch = match channel {
        // NOLINT: a MIDI channel above 255 is malformed; skipping the event via None is correct
        Match::Specific(c) => u8::try_from(c).ok()?,
        Match::All => 0,
    };
    Some((k, ch))
}

/// Parses CLAP input events into timed MIDI events using pre-allocated `midi_scratch`.
fn parse_midi_events(input_events: &InputEvents, midi_scratch: &mut Vec<TimedMidiEvent>) {
    midi_scratch.clear();
    for event in input_events {
        let timing = event.header().time();
        let timed = if let Some(note_on) = event.as_event::<NoteOnEvent>() {
            let Some((k, ch)) = extract_key_channel(note_on.key(), note_on.channel()) else {
                continue;
            };
            TimedMidiEvent {
                timing,
                event: MidiEvent::NoteOn {
                    channel: ch,
                    note: k,
                    velocity: note_on.velocity() as f32,
                },
            }
        } else if let Some(note_off) = event.as_event::<NoteOffEvent>() {
            let Some((k, ch)) = extract_key_channel(note_off.key(), note_off.channel()) else {
                continue;
            };
            TimedMidiEvent {
                timing,
                event: MidiEvent::NoteOff {
                    channel: ch,
                    note: k,
                    velocity: 0.0,
                },
            }
        } else {
            continue;
        };

        midi_scratch.push(timed);
    }
}

/// Interleaves input port channels into a contiguous buffer.
fn interleave_input(
    buffer: &mut Vec<f32>,
    audio: &Audio,
    frames: usize,
    state: &mut AudioThreadState,
) {
    if let Some(input_port) = audio.input_port(0) {
        let channel_count = input_port.channel_count() as usize;
        // NOLINT: real-time audio callback — an unavailable/non-f32 input port must be skipped silently; logging/allocation is forbidden on the audio thread
        if let Ok(channels) = input_port.channels()
            && let Some(input_channels) = channels.as_f32()
        {
            let needed_size = frames * channel_count;
            ensure_buffer_size(buffer, needed_size);
            state.hardware_channels = channel_count;

            for (c, ch_buf) in input_channels.iter().enumerate() {
                for (f, sample) in ch_buf.iter().enumerate() {
                    let idx = f * channel_count + c;
                    if idx < buffer.len() {
                        buffer[idx] = *sample;
                    }
                }
            }
        }
    }
}

/// Ensures `buffer` has at least `needed_size` elements.
fn ensure_buffer_size(buffer: &mut Vec<f32>, needed_size: usize) {
    if buffer.len() < needed_size {
        buffer.resize(needed_size, 0.0);
    }
}

/// Returns an input slice reference if the buffer is non-empty.
fn input_slice(buffer: &[f32], needed_size: usize) -> Option<&[f32]> {
    if buffer.is_empty() {
        None
    } else {
        Some(&buffer[..needed_size])
    }
}

/// De-interleaves a contiguous buffer into separate output channels.
fn deinterleave_output(
    interleaved: &[f32],
    output_channels: &mut clack_plugin::process::audio::OutputChannels<f32>,
    channel_count: usize,
) {
    for (c, ch_buf) in output_channels.iter_mut().enumerate() {
        for (f, sample) in ch_buf.iter_mut().enumerate() {
            let idx = f * channel_count + c;
            if idx < interleaved.len() {
                *sample = interleaved[idx];
            }
        }
    }
}

clack_export_entry!(SinglePluginEntry<TonaRackClapPlugin>);

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, io::Cursor};

    use super::*;
    use crate::{
        audio::persistence::{ExportGraphData, ExportNode},
        core::state::WireData,
    };

    const TEST_SAMPLE_RATE: f32 = 48_000.0;
    const TEST_FREQ_HZ: f32 = 4_186.01;
    const TEST_NUM_SAMPLES: usize = 4_096;

    #[test]
    fn clap_state_stream_roundtrips_export_graph_data() {
        let osc_id = uuid::Uuid::from_u128(0x101);
        let out_id = uuid::Uuid::from_u128(0x202);
        let mut parameters = BTreeMap::new();
        parameters.insert("cutoff".to_string(), 1_200.0_f32);
        let original = ExportGraphData {
            nodes: vec![
                ExportNode {
                    uuid: osc_id,
                    module_name: "Oscillator".to_string(),
                    parameters,
                    sample_path: None,
                },
                ExportNode {
                    uuid: out_id,
                    module_name: "AudioOut".to_string(),
                    parameters: BTreeMap::new(),
                    sample_path: None,
                },
            ],
            wires: vec![WireData {
                source_node: osc_id,
                source_port: "Out".to_string(),
                dest_node: out_id,
                dest_port: "In".to_string(),
                color: bevy::color::LinearRgba::WHITE,
            }],
        };

        let bytes = serialize_export_state(&original).expect("serialize state");
        assert!(!bytes.is_empty(), "serialized CLAP state must be non-empty");

        let mut sink = Vec::new();
        {
            use std::io::Write;
            let mut out_stream = clack_plugin::stream::OutputStream::from_writer(&mut sink);
            out_stream.write_all(&bytes).expect("write CLAP stream");
        }
        let mut cursor = Cursor::new(sink);
        let mut in_stream = clack_plugin::stream::InputStream::from_reader(&mut cursor);
        let restored = deserialize_state(&mut in_stream).expect("deserialize state");

        assert_eq!(restored.nodes.len(), 2);
        assert_eq!(restored.wires.len(), 1);
        assert_eq!(restored.nodes[0].uuid, osc_id);
        assert_eq!(restored.nodes[0].module_name, "Oscillator");
        assert_eq!(
            restored.nodes[0].parameters.get("cutoff"),
            Some(&1_200.0_f32)
        );
        assert_eq!(restored.wires[0].dest_node, out_id);
    }

    #[test]
    fn clap_polyblep_saw_reduces_step_discontinuity_vs_naive_saw() {
        let dt = TEST_FREQ_HZ / TEST_SAMPLE_RATE;
        let mut phase = 0.0_f32;
        let mut prev_blep = 0.0_f32;
        let mut prev_naive = 0.0_f32;
        let mut max_diff_blep = 0.0_f32;
        let mut max_diff_naive = 0.0_f32;
        for i in 0..TEST_NUM_SAMPLES {
            let blep = bandlimited_saw_clap(phase, dt);
            let naive = 2.0 * phase - 1.0;
            assert!(blep.is_finite());
            if i > 0 {
                max_diff_blep = max_diff_blep.max((blep - prev_blep).abs());
                max_diff_naive = max_diff_naive.max((naive - prev_naive).abs());
            }
            prev_blep = blep;
            prev_naive = naive;
            phase = (phase + dt).fract();
        }
        assert!(
            max_diff_blep < max_diff_naive * 0.85,
            "PolyBLEP saw must smooth wrap discontinuity: blep={max_diff_blep:.4} vs naive={max_diff_naive:.4}"
        );
    }

    #[test]
    fn clap_descriptor_exposes_null_terminated_features() {
        let desc = TonaRackClapPlugin::get_descriptor();
        let features: Vec<&CStr> = desc.features().collect();
        assert_eq!(features.len(), 3);
        let raw = desc.as_raw();
        assert!(!raw.features.is_null());
        // SAFETY: `clack` guarantees `features` is NULL-terminated when `.with_features(...)` is populated.
        let sentinel = unsafe { *raw.features.add(features.len()) };
        assert!(sentinel.is_null(), "CLAP features array must end with NULL");
    }
}
