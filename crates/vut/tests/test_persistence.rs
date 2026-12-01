use bevy::prelude::*;
use vut::persistence::{SaveStateKey, SerializedValue, SerializedWindow, VutState};

fn setup_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(vut::persistence::VutPersistencePlugin);
    app
}

#[test]
fn test_state_key_save_float() {
    let mut app = setup_test_app();

    // Trigger a SaveStateKey event to persist a float value
    app.world_mut().commands().trigger(SaveStateKey {
        key: "test_fader".to_string(),
        value: SerializedValue::Float(0.75),
    });
    app.world_mut().flush();

    // Need to run observers
    app.update();

    let state = app.world().resource::<VutState>();
    assert!(
        state.values.contains_key("test_fader"),
        "Key should exist in VutState"
    );

    match &state.values["test_fader"] {
        SerializedValue::Float(v) => {
            assert!((*v - 0.75).abs() < f32::EPSILON, "Value should be 0.75");
        }
        other => panic!("Expected Float, got {other:?}"),
    }
}

#[test]
fn test_state_key_save_bool() {
    let mut app = setup_test_app();

    app.world_mut().commands().trigger(SaveStateKey {
        key: "toggle_1".to_string(),
        value: SerializedValue::Bool(true),
    });
    app.update();

    let state = app.world().resource::<VutState>();
    match &state.values["toggle_1"] {
        SerializedValue::Bool(v) => assert!(v, "Boolean should be true"),
        other => panic!("Expected Bool, got {other:?}"),
    }
}

#[test]
fn test_state_key_save_overwrite() {
    let mut app = setup_test_app();

    app.world_mut().commands().trigger(SaveStateKey {
        key: "val".to_string(),
        value: SerializedValue::Float(1.0),
    });
    app.update();

    app.world_mut().commands().trigger(SaveStateKey {
        key: "val".to_string(),
        value: SerializedValue::Float(2.0),
    });
    app.update();

    let state = app.world().resource::<VutState>();
    match &state.values["val"] {
        SerializedValue::Float(v) => {
            assert!((*v - 2.0).abs() < f32::EPSILON, "Should hold latest value");
        }
        other => panic!("Expected Float, got {other:?}"),
    }
}

#[test]
fn test_vut_state_json_roundtrip() {
    let mut state = VutState::default();
    state
        .values
        .insert("fader_1".to_string(), SerializedValue::Float(0.5));
    state
        .values
        .insert("toggle_x".to_string(), SerializedValue::Bool(true));
    state
        .values
        .insert("radio_mode".to_string(), SerializedValue::Usize(2));
    state.values.insert(
        "name".to_string(),
        SerializedValue::String("test".to_string()),
    );
    state.windows.insert(
        "synth_window".to_string(),
        SerializedWindow {
            is_open: true,
            min_width: 300.0,
            min_height: 200.0,
            dock_target: Some("main_dock".to_string()),
            pos_x: Some(100.0),
            pos_y: Some(50.0),
        },
    );

    let json = serde_json::to_string_pretty(&state).unwrap();
    let loaded: VutState = serde_json::from_str(&json).unwrap();

    // Verify values
    assert_eq!(loaded.values.len(), 4);
    match &loaded.values["fader_1"] {
        SerializedValue::Float(v) => assert!((*v - 0.5).abs() < f32::EPSILON),
        _ => panic!("Expected Float"),
    }
    match &loaded.values["toggle_x"] {
        SerializedValue::Bool(v) => assert!(*v),
        _ => panic!("Expected Bool"),
    }
    match &loaded.values["radio_mode"] {
        SerializedValue::Usize(v) => assert_eq!(*v, 2),
        _ => panic!("Expected Usize"),
    }
    match &loaded.values["name"] {
        SerializedValue::String(v) => assert_eq!(v, "test"),
        _ => panic!("Expected String"),
    }

    // Verify windows
    assert_eq!(loaded.windows.len(), 1);
    let win = &loaded.windows["synth_window"];
    assert!(win.is_open);
    assert!((win.min_width - 300.0).abs() < f32::EPSILON);
    assert_eq!(win.dock_target, Some("main_dock".to_string()));
    assert_eq!(win.pos_x, Some(100.0));
}

#[test]
fn test_vut_state_default_empty() {
    let state = VutState::default();
    assert_eq!(state.values.len(), 0);
    assert_eq!(state.windows.len(), 0);
    assert_eq!(state.split_panes.len(), 0);
}
