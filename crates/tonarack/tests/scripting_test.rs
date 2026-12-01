use std::sync::Arc;

use audio_engine::{
    commands::AudioCommand, data_model::MidiEvent, engine::AudioDiagnostics,
    queues::CommandReceiver,
};
use bevy::prelude::*;
use tonarack::audio::{
    backend::AudioBackend,
    midi_mapping::MidiEventMessage,
    scripting::{ControlSurfaceScripts, ScriptingPlugin},
};

#[test]
fn test_scripting_midi_cc() {
    // Initialize Python interpreter manually
    pyo3::Python::initialize();

    // Create the script file relative to CWD at runtime
    let script_dir = std::path::Path::new("assets/scripts/control_surfaces");
    std::fs::create_dir_all(script_dir).unwrap();
    let script_path = script_dir.join("test_surface.py");
    std::fs::write(
        &script_path,
        r#"
def on_midi_cc(daw, channel, controller, value):
    print("Python CC: {}, {}, {}".format(channel, controller, value))
    daw.set_param("00000000-0000-0000-0000-000000000000", "volume", value / 127.0)
"#,
    )
    .unwrap();

    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);

    // Add LogPlugin to see what's happening
    app.add_plugins(bevy::log::LogPlugin {
        level: bevy::log::Level::DEBUG,
        filter: "tona=debug".to_string(),
        ..default()
    });

    app.add_message::<MidiEventMessage>();

    app.add_plugins(ScriptingPlugin);

    // Setup mock AudioBackend
    let command_queue = audio_engine::queues::CommandQueue::with_capacity(32);
    let status_queue = Arc::new(audio_engine::queues::StatusQueue::new());
    let undo_queue = Arc::new(audio_engine::queues::UndoQueue::new());
    let diagnostics = AudioDiagnostics::default();

    let backend = AudioBackend {
        command_sender: command_queue.clone(),
        diagnostics,
        status_queue,
        undo_queue,
        ..Default::default()
    };
    app.insert_resource(backend);

    // Run startup systems to load scripts
    app.update();

    // Verify that the script was loaded
    {
        let scripts = app.world().resource::<ControlSurfaceScripts>();
        assert!(!scripts.modules.is_empty(), "No scripts loaded!");
    }

    // Send a MIDI CC event
    let test_event = MidiEventMessage {
        event: MidiEvent::ControlChange {
            channel: 1,
            controller: 10,
            value: 127.0,
        },
    };

    app.world_mut().write_message(test_event);

    app.update();

    // Verify that the command was sent to the mock queue
    let mut found = false;
    while let Some(cmd) = command_queue.try_receive() {
        if let AudioCommand::UpdateParam(node_id, param_name, value) = cmd {
            assert_eq!(
                node_id.0,
                uuid::Uuid::nil(),
                "Expected node_id from script to be all-zeros"
            );
            assert_eq!(param_name, "volume");
            assert_eq!(value, 1.0);
            found = true;
            break;
        }
    }
    assert!(found, "UpdateParam command not found in queue");

    // Clean up script file and any empty directories created under `crates/tonarack/assets`
    if let Err(e) = std::fs::remove_file(&script_path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("Failed to remove file: {e:?}");
    }
    for dir in [
        std::path::Path::new("assets/scripts/control_surfaces"),
        std::path::Path::new("assets/scripts"),
        std::path::Path::new("assets"),
    ] {
        if let Err(e) = std::fs::remove_dir(dir)
            && !matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
            )
        {
            eprintln!("Failed to remove dir {}: {e:?}", dir.display());
        }
    }
}
