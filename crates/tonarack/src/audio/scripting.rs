use std::{fs, path::Path};

use audio_engine::queues::CommandQueue;
use bevy::prelude::*;
use pyo3::prelude::*;

#[pyclass(from_py_object)]
#[derive(Clone, Debug)]
pub struct DawControl {
    pub sender: CommandQueue,
}

#[pymethods]
impl DawControl {
    pub fn set_param(&self, node_id_str: String, param_name: String, value: f32) {
        let uuid = match uuid::Uuid::parse_str(&node_id_str) {
            Ok(uuid) => uuid,
            Err(e) => {
                error!("Invalid node id {node_id_str:?} for set_param: {e}");
                return;
            }
        };
        if let Err(e) = self
            .sender
            .send(audio_engine::commands::AudioCommand::UpdateParam(
                audio_engine::graph::NodeId(uuid),
                param_name.into(),
                value,
            ))
        {
            error!("Failed to send UpdateParam command: {:?}", e);
        }
    }

    pub fn play_clip(&self, track_index: usize, scene_index: usize) {
        if let Err(e) = self
            .sender
            .send(audio_engine::commands::AudioCommand::PlayClip {
                track_index,
                scene_index,
            })
        {
            error!("Failed to send PlayClip command: {:?}", e);
        }
    }

    pub fn stop_transport(&self) {
        if let Err(e) = self
            .sender
            .send(audio_engine::commands::AudioCommand::SetTransportPlaying(
                false,
            ))
        {
            error!("Failed to send SetTransportPlaying(false) command: {:?}", e);
        }
    }

    pub fn start_transport(&self) {
        if let Err(e) = self
            .sender
            .send(audio_engine::commands::AudioCommand::SetTransportPlaying(
                true,
            ))
        {
            error!("Failed to send SetTransportPlaying(true) command: {:?}", e);
        }
    }

    pub fn trigger_note(&self, node_id_str: String, note: u8, velocity: f32) {
        let uuid = match uuid::Uuid::parse_str(&node_id_str) {
            Ok(uuid) => uuid,
            Err(e) => {
                error!("Invalid node id {node_id_str:?} for trigger_note: {e}");
                return;
            }
        };
        if let Err(e) = self
            .sender
            .send(audio_engine::commands::AudioCommand::SendNodeMessage(
                audio_engine::graph::NodeId(uuid),
                audio_engine::graph::GraphMessage::TriggerNote { note, velocity },
            ))
        {
            error!("Failed to send TriggerNote command: {:?}", e);
        }
    }

    pub fn release_note(&self, node_id_str: String, note: u8) {
        let uuid = match uuid::Uuid::parse_str(&node_id_str) {
            Ok(uuid) => uuid,
            Err(e) => {
                error!("Invalid node id {node_id_str:?} for release_note: {e}");
                return;
            }
        };
        if let Err(e) = self
            .sender
            .send(audio_engine::commands::AudioCommand::SendNodeMessage(
                audio_engine::graph::NodeId(uuid),
                audio_engine::graph::GraphMessage::ReleaseNote { note },
            ))
        {
            error!("Failed to send ReleaseNote command: {:?}", e);
        }
    }
}

#[derive(Resource, Default, Debug)]
pub struct ControlSurfaceScripts {
    pub modules: Vec<Py<PyModule>>,
}

#[derive(Debug)]
pub struct ScriptingPlugin;

impl Plugin for ScriptingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ControlSurfaceScripts>();
        app.add_systems(Startup, load_scripts);
        app.add_systems(Update, handle_midi_via_script);
    }
}

/// Checks whether the given directory contains any `.py` files.
fn has_python_scripts(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries
        .flatten()
        .any(|e| e.path().extension().is_some_and(|ext| ext == "py"))
}

/// Loads a single Python script file into the control surface scripts list.
fn load_python_script_file(
    py: Python<'_>,
    path: &std::path::Path,
    scripts: &mut ControlSurfaceScripts,
) {
    let code = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(e) => {
            error!("Failed to read script file {:?}: {:?}", path, e);
            return;
        }
    };

    let Some(filename) = path.file_name().and_then(|s| s.to_str()) else {
        error!("Script path has non-UTF-8 filename: {:?}", path);
        return;
    };
    let Some(module_name) = path.file_stem().and_then(|s| s.to_str()) else {
        error!("Script path has non-UTF-8 file stem: {:?}", path);
        return;
    };

    let Ok(c_code) = std::ffi::CString::new(code) else {
        error!("Script code contains NUL byte: {}", filename);
        return;
    };
    let Ok(c_filename) = std::ffi::CString::new(filename) else {
        error!("Script filename contains NUL byte: {}", filename);
        return;
    };
    let Ok(c_module_name) = std::ffi::CString::new(module_name) else {
        error!("Script module name contains NUL byte: {}", module_name);
        return;
    };

    match PyModule::from_code(
        py,
        c_code.as_c_str(),
        c_filename.as_c_str(),
        c_module_name.as_c_str(),
    ) {
        Ok(module) => {
            scripts.modules.push(module.into());
            info!("Loaded script: {}", filename);
        }
        Err(e) => {
            error!("Failed to compile script {}: {:?}", filename, e);
        }
    }
}

fn load_scripts(mut scripts: ResMut<ControlSurfaceScripts>) {
    let script_dir = Path::new("assets/scripts/control_surfaces");
    if !script_dir.exists()
        && let Err(e) = fs::create_dir_all(script_dir)
    {
        error!("Failed to create script directory: {:?}", e);
        return;
    }

    if !has_python_scripts(script_dir) {
        return;
    }

    let entries = match fs::read_dir(script_dir) {
        Ok(e) => e,
        Err(e) => {
            error!("Failed to read script directory: {:?}", e);
            return;
        }
    };

    Python::try_attach(|py| {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "py") {
                load_python_script_file(py, &path, &mut scripts);
            }
        }
    })
    .unwrap_or_else(|| warn!("Python not initialized, skipping control surface scripts"));
}

/// Handles MIDI events via Python scripts.
pub fn handle_midi_via_script(
    scripts: Res<ControlSurfaceScripts>,
    mut midi_events: MessageReader<crate::audio::midi_mapping::MidiEventMessage>,
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
) {
    if scripts.modules.is_empty() {
        return;
    }

    let Some(backend) = backend else {
        return;
    };

    let daw_control = DawControl {
        sender: backend.command_sender.clone(),
    };

    Python::try_attach(|py| {
        let events: Vec<_> = midi_events.read().collect();

        for module_ref in &scripts.modules {
            for event_msg in &events {
                dispatch_midi_event_to_script(py, module_ref, &daw_control, &event_msg.event);
            }
        }
    })
    .unwrap_or_else(|| warn!("Python not attached, cannot handle MIDI via scripts"));
}

/// Dispatches a single MIDI event to a Python script module.
fn dispatch_midi_event_to_script(
    py: Python<'_>,
    module: &Py<PyModule>,
    daw_control: &DawControl,
    event: &audio_engine::data_model::MidiEvent,
) {
    use audio_engine::data_model::MidiEvent;
    match event {
        MidiEvent::NoteOn {
            channel,
            note,
            velocity,
        } => {
            // NOLINT: getattr fails when the script does not define this optional MIDI handler, which is expected; only call errors are surfaced
            if let Ok(func) = module.getattr(py, "on_midi_note_on")
                && let Err(e) = func.call1(py, (daw_control.clone(), *channel, *note, *velocity))
            {
                error!("Script on_midi_note_on error: {e:?}");
            }
        }
        MidiEvent::NoteOff {
            channel,
            note,
            velocity,
        } => {
            // NOLINT: getattr fails when the script does not define this optional MIDI handler, which is expected; only call errors are surfaced
            if let Ok(func) = module.getattr(py, "on_midi_note_off")
                && let Err(e) = func.call1(py, (daw_control.clone(), *channel, *note, *velocity))
            {
                error!("Script on_midi_note_off error: {e:?}");
            }
        }
        MidiEvent::PitchBend { channel, value } => {
            // NOLINT: getattr fails when the script does not define this optional MIDI handler, which is expected; only call errors are surfaced
            if let Ok(func) = module.getattr(py, "on_midi_pitch_bend")
                && let Err(e) = func.call1(py, (daw_control.clone(), *channel, *value))
            {
                error!("Script on_midi_pitch_bend error: {e:?}");
            }
        }
        MidiEvent::PolyPressure {
            channel,
            note,
            pressure,
        } => {
            // NOLINT: getattr fails when the script does not define this optional MIDI handler, which is expected; only call errors are surfaced
            if let Ok(func) = module.getattr(py, "on_midi_poly_pressure")
                && let Err(e) = func.call1(py, (daw_control.clone(), *channel, *note, *pressure))
            {
                error!("Script on_midi_poly_pressure error: {e:?}");
            }
        }
        MidiEvent::ChannelPressure { channel, pressure } => {
            // NOLINT: getattr fails when the script does not define this optional MIDI handler, which is expected; only call errors are surfaced
            if let Ok(func) = module.getattr(py, "on_midi_channel_pressure")
                && let Err(e) = func.call1(py, (daw_control.clone(), *channel, *pressure))
            {
                error!("Script on_midi_channel_pressure error: {e:?}");
            }
        }
        MidiEvent::ControlChange {
            channel,
            controller,
            value,
        } => {
            // NOLINT: getattr fails when the script does not define this optional MIDI handler, which is expected; only call errors are surfaced
            if let Ok(func) = module.getattr(py, "on_midi_cc")
                && let Err(e) = func.call1(py, (daw_control.clone(), *channel, *controller, *value))
            {
                error!("Script on_midi_cc error: {e:?}");
            }
        }
        _ => {}
    }
}
