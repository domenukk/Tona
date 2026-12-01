use audio_engine::tuning::Tuning;
use bevy::prelude::*;
use vut_audio::widgets::microtonal_scale::{
    MicrotonalScale, MicrotonalScaleContentContainer, MicrotonalScaleState,
};

#[test]
fn test_microtonal_scale_creation() {
    let mut harness = vut_audio::new_audio_test_harness();

    let widget = MicrotonalScale::new(None);
    let entity = harness.spawn(widget);

    let state = harness.get::<MicrotonalScaleState>(entity);
    assert_eq!(state.selected_note, None);
    assert_ne!(state.tuning.notes.len(), 0); // Default tuning should have notes
}

#[test]
fn test_microtonal_scale_note_selection() {
    let mut harness = vut_audio::new_audio_test_harness();

    let widget = MicrotonalScale::new(None);
    let entity = harness.spawn(widget);

    // Find the container
    let container_entities = harness.query_entities::<MicrotonalScaleContentContainer>();
    assert_eq!(container_entities.len(), 1);
    let container = container_entities[0];

    // Get children of container
    let children = harness.children(container).unwrap();
    assert!(children.len() >= 2);
    let kbd_container = children[1]; // The second child is the keyboard

    // Get keys
    let keys = harness.children(kbd_container).unwrap();
    assert_ne!(keys.len(), 0);

    let key_to_click = keys[0];

    // Simulate click
    harness.simulate_click(key_to_click);

    // Advance systems to run observers
    harness.tick(1);

    let state = harness.get::<MicrotonalScaleState>(entity);
    assert_eq!(state.selected_note, Some(0));
}

#[test]
fn test_microtonal_scale_update() {
    let mut harness = vut_audio::new_audio_test_harness();

    let widget = MicrotonalScale::new(None);
    let entity = harness.spawn(widget);

    // Verify initial number of keys (default is 12-TET)
    let container_entities = harness.query_entities::<MicrotonalScaleContentContainer>();
    let container = container_entities[0];
    let children = harness.children(container).unwrap();
    let kbd_container = children[1];
    let keys = harness.children(kbd_container).unwrap();
    assert_eq!(keys.len(), 12);

    // Create a new tuning with 5 notes
    let new_scl = "5-TET\n5\n200.0\n400.0\n600.0\n800.0\n2/1\n";
    let new_tuning = Tuning::from_scl(new_scl, None).unwrap();

    // Update state
    let mut query = harness.app.world_mut().query::<&mut MicrotonalScaleState>();
    let mut state = query.get_mut(harness.app.world_mut(), entity).unwrap();
    state.tuning = new_tuning;

    // Tick to trigger update system
    harness.tick(1);

    // Verify new number of keys
    let children = harness.children(container).unwrap();
    let kbd_container = children[1];
    let keys = harness.children(kbd_container).unwrap();
    assert_eq!(keys.len(), 5);
}
