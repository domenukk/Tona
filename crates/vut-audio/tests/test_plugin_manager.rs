use bevy::prelude::*;
use vut::{Interaction, widgets::text_input::TextInputState};
use vut_audio::widgets::plugin_manager::{
    PluginInfo, PluginManagerCategoryMarker, PluginManagerListMarker, PluginManagerState,
    PluginManagerWidget, ScanStatus,
};

#[test]
fn test_plugin_manager_creation() {
    let mut harness = vut_audio::new_audio_test_harness();

    let plugins = vec![
        PluginInfo {
            name: "Synth1".to_string(),
            category: "CLAP".to_string(),
            path: "/path/to/synth1.clap".to_string(),
            scan_status: ScanStatus::Success,
        },
        PluginInfo {
            name: "Delay1".to_string(),
            category: "VST3".to_string(),
            path: "/path/to/delay1.vst3".to_string(),
            scan_status: ScanStatus::Success,
        },
    ];

    let widget = PluginManagerWidget::new(plugins);
    harness.spawn(widget);

    // Verify state
    let state_entities = harness.query_entities::<PluginManagerState>();
    assert_eq!(state_entities.len(), 1);

    let state = harness.get::<PluginManagerState>(state_entities[0]);
    assert_eq!(state.all_plugins.len(), 2);
    assert_eq!(state.all_plugins[0].name, "Synth1");
}

#[test]
fn test_plugin_manager_search() {
    let mut harness = vut_audio::new_audio_test_harness();

    let plugins = vec![
        PluginInfo {
            name: "Synth1".to_string(),
            category: "CLAP".to_string(),
            path: "/path/to/synth1.clap".to_string(),
            scan_status: ScanStatus::Success,
        },
        PluginInfo {
            name: "Delay1".to_string(),
            category: "VST3".to_string(),
            path: "/path/to/delay1.vst3".to_string(),
            scan_status: ScanStatus::Success,
        },
    ];

    let widget = PluginManagerWidget::new(plugins);
    harness.spawn(widget);

    // Find search box
    let search_entities =
        harness.query_entities::<vut_audio::widgets::plugin_manager::PluginManagerSearchMarker>();
    assert_eq!(search_entities.len(), 1);
    let search_entity = search_entities[0];

    // Mock search input
    harness
        .app
        .world_mut()
        .entity_mut(search_entity)
        .insert(TextInputState {
            value: "Delay".to_string(),
            ..default()
        });

    // Tick to let update run
    harness.tick(1);

    // Verify state updated
    let state_entities = harness.query_entities::<PluginManagerState>();
    let state = harness.get::<PluginManagerState>(state_entities[0]);
    assert_eq!(state.current_filter, "Delay");

    // Verify list filtered
    // We need to check the children of the list container
    let list_entities = harness.query_entities::<PluginManagerListMarker>();
    assert_eq!(list_entities.len(), 1);
    let list_entity = list_entities[0];

    let children = harness.app.world().get::<Children>(list_entity).unwrap();
    // Should only contain Delay1
    assert_eq!(children.len(), 1);
}

#[test]
fn test_plugin_manager_category() {
    let mut harness = vut_audio::new_audio_test_harness();

    let plugins = vec![
        PluginInfo {
            name: "Synth1".to_string(),
            category: "CLAP".to_string(),
            path: "/path/to/synth1.clap".to_string(),
            scan_status: ScanStatus::Success,
        },
        PluginInfo {
            name: "Delay1".to_string(),
            category: "VST3".to_string(),
            path: "/path/to/delay1.vst3".to_string(),
            scan_status: ScanStatus::Success,
        },
    ];

    let widget = PluginManagerWidget::new(plugins);
    harness.spawn(widget);

    // Find category button for VST3
    let mut target_cat_entity = Entity::PLACEHOLDER;
    let cat_entities = harness.query_entities::<PluginManagerCategoryMarker>();
    for entity in cat_entities {
        let marker = harness.get::<PluginManagerCategoryMarker>(entity);
        if marker.0 == "VST3" {
            target_cat_entity = entity;
            break;
        }
    }
    assert_ne!(target_cat_entity, Entity::PLACEHOLDER);

    // Simulate click by setting Interaction manually
    harness
        .app
        .world_mut()
        .entity_mut(target_cat_entity)
        .insert(Interaction::Pressed);
    harness.tick(1);
    harness
        .app
        .world_mut()
        .entity_mut(target_cat_entity)
        .insert(Interaction::None);

    // Verify state updated
    let state_entities = harness.query_entities::<PluginManagerState>();
    let state = harness.get::<PluginManagerState>(state_entities[0]);
    assert_eq!(state.current_category, "VST3");

    // Verify list filtered
    let list_entities = harness.query_entities::<PluginManagerListMarker>();
    let list_entity = list_entities[0];
    let children = harness.app.world().get::<Children>(list_entity).unwrap();
    // Should only contain Delay1
    assert_eq!(children.len(), 1);
}

#[test]
fn test_plugin_manager_instantiate_event() {
    #[derive(Resource, Default)]
    struct EventReceived(bool);

    fn check_event(
        mut events: bevy::prelude::MessageReader<
            vut_audio::widgets::plugin_manager::InstantiatePluginEvent,
        >,
        mut received: ResMut<EventReceived>,
    ) {
        for ev in events.read() {
            if ev.path == "/path/to/synth1.clap" {
                received.0 = true;
            }
        }
    }

    let mut harness = vut_audio::new_audio_test_harness();

    let plugins = vec![PluginInfo {
        name: "Synth1".to_string(),
        category: "CLAP".to_string(),
        path: "/path/to/synth1.clap".to_string(),
        scan_status: ScanStatus::Success,
    }];

    let widget = PluginManagerWidget::new(plugins);
    harness.spawn(widget);

    // Find the plugin item
    let item_entities =
        harness.query_entities::<vut_audio::widgets::plugin_manager::PluginItemMarker>();
    assert_eq!(item_entities.len(), 1);
    let item_entity = item_entities[0];

    // Simulate click
    harness
        .app
        .world_mut()
        .entity_mut(item_entity)
        .insert(Interaction::Pressed);

    // Tick to let update run
    harness.tick(1);

    harness.app.insert_resource(EventReceived(false));
    harness.app.add_systems(Update, check_event);

    // Tick again to run the check system
    harness.tick(1);

    let received = harness.app.world().resource::<EventReceived>();
    assert!(received.0, "Expected InstantiatePluginEvent to be received");
}
