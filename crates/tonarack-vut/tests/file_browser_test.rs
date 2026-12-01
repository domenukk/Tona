use bevy::prelude::*;
use tonarack::modules::sampler::LoadSampleFromPath;
use tonarack_vut::ui::handlers::{PreviewPlayerState, handle_file_browser_file_clicked};
use vut_audio::widgets::file_browser::FileBrowserFileClicked;

#[derive(Resource, Default)]
struct EventReceived(bool);

fn listen_for_event(
    mut events: MessageReader<LoadSampleFromPath>,
    mut received: ResMut<EventReceived>,
) {
    for _ in events.read() {
        received.0 = true;
    }
}

#[test]
fn test_file_browser_preview() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);

    // Register message type
    app.add_message::<LoadSampleFromPath>();

    // Init resource
    app.init_resource::<PreviewPlayerState>();
    app.insert_resource(EventReceived(false));

    // Add observer
    app.add_observer(handle_file_browser_file_clicked);

    // Add system to listen for event
    app.add_systems(Update, listen_for_event);

    app.update(); // Run startup

    // Trigger event
    let file_path = "assets/audio/test_kick.wav".to_string();
    app.world_mut().trigger(FileBrowserFileClicked {
        target: Entity::from_raw_u32(0).unwrap(), // Dummy entity
        file_path,
    });

    app.update(); // Process observer and systems

    // Check if LoadSampleFromPath event was written
    let received = app.world().resource::<EventReceived>();
    assert!(received.0, "LoadSampleFromPath event not emitted");
}

#[test]
fn test_file_browser_filtering() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);

    let list_entity = app
        .world_mut()
        .spawn((
            vut_audio::widgets::file_browser::FileBrowserListMarker,
            Node::default(),
        ))
        .id();

    let all_files = vec![
        ("samples/kick.wav".to_string(), "Kick".to_string()),
        ("samples/snare.wav".to_string(), "Snare".to_string()),
    ];

    let browser_entity = app
        .world_mut()
        .spawn((
            vut_audio::widgets::file_browser::FileBrowserState {
                all_files,
                current_filter: String::new(),
                current_tag: None,
                favorites: Vec::new(),
                show_favorites: false,
            },
            Node::default(),
        ))
        .id();
    assert!(
        app.world()
            .get::<vut_audio::widgets::file_browser::FileBrowserState>(browser_entity)
            .is_some(),
        "Browser state entity should exist"
    );

    let search_entity = app
        .world_mut()
        .spawn((
            vut::widgets::text_input::TextInputState {
                value: "kick".to_string(),
                ..default()
            },
            vut_audio::widgets::file_browser::FileBrowserSearchMarker,
        ))
        .id();
    assert!(
        app.world()
            .get::<vut_audio::widgets::file_browser::FileBrowserSearchMarker>(search_entity)
            .is_some(),
        "Search marker entity should exist"
    );

    app.add_systems(
        Update,
        vut_audio::widgets::file_browser::update_file_browser,
    );

    app.update(); // Run system

    // Verify that only kick.wav is spawned as child of list_entity
    let children = app.world().get::<Children>(list_entity);
    assert!(children.is_some(), "No children spawned");
    let children = children.unwrap();
    assert_eq!(children.len(), 1, "Expected 1 child (kick.wav)");
}
