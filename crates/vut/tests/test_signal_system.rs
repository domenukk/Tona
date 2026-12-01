use bevy::prelude::*;
use vut::signals::{OnChange, Signal, SignalCommandsExt};

fn setup_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(vut::persistence::VutPersistencePlugin);
    app
}

#[test]
fn test_signal_creation_f32() {
    let mut app = setup_test_app();
    let sig = app.world_mut().spawn(Signal::new(42.0_f32)).id();

    let val = app.world().get::<Signal<f32>>(sig).unwrap();
    assert!(
        (val.value - 42.0).abs() < f32::EPSILON,
        "Signal should hold initial value 42.0"
    );
}

#[test]
fn test_signal_creation_bool() {
    let mut app = setup_test_app();
    let sig = app.world_mut().spawn(Signal::new(true)).id();

    let val = app.world().get::<Signal<bool>>(sig).unwrap();
    assert!(val.value, "Signal<bool> should initially be true");
}

#[test]
fn test_signal_dedup_same_value() {
    // Setting a signal to its current value should NOT trigger OnChange.
    let mut app = setup_test_app();
    let sig = app.world_mut().spawn(Signal::new(5.0_f32)).id();

    // Add a counter component to detect if OnChange fires
    let counter = app.world_mut().spawn(Signal::new(0_usize)).id();

    // Observe OnChange on the signal entity and increment counter
    let counter_clone = counter;
    app.world_mut().entity_mut(sig).observe(
        move |_trigger: On<OnChange<f32>>, mut query: Query<&mut Signal<usize>>| {
            if let Ok(mut c) = query.get_mut(counter_clone) {
                c.value += 1;
            }
        },
    );

    // Set to same value
    app.world_mut().commands().set_signal(sig, 5.0_f32);
    app.world_mut().flush();

    let count = app.world().get::<Signal<usize>>(counter).unwrap().value;
    assert_eq!(
        count, 0,
        "OnChange should NOT fire when value doesn't change"
    );
}

#[test]
fn test_signal_change_triggers_event() {
    let mut app = setup_test_app();
    let sig = app.world_mut().spawn(Signal::new(1.0_f32)).id();

    // Use a counter to track OnChange fires
    let counter = app.world_mut().spawn(Signal::new(0_usize)).id();

    let counter_clone = counter;
    app.world_mut().entity_mut(sig).observe(
        move |_trigger: On<OnChange<f32>>, mut query: Query<&mut Signal<usize>>| {
            if let Ok(mut c) = query.get_mut(counter_clone) {
                c.value += 1;
            }
        },
    );

    // Set to a different value
    app.world_mut().commands().set_signal(sig, 2.0_f32);
    app.world_mut().flush();

    let count = app.world().get::<Signal<usize>>(counter).unwrap().value;
    assert_eq!(
        count, 1,
        "OnChange should fire exactly once on value change"
    );

    // Verify the signal holds the new value
    let val = app.world().get::<Signal<f32>>(sig).unwrap().value;
    assert!((val - 2.0).abs() < f32::EPSILON);
}

#[test]
fn test_signal_multiple_types_coexist() {
    let mut app = setup_test_app();

    let sig_f32 = app.world_mut().spawn(Signal::new(1.0_f32)).id();
    let sig_bool = app.world_mut().spawn(Signal::new(false)).id();
    let sig_usize = app.world_mut().spawn(Signal::new(42_usize)).id();

    // All three should coexist and be independently queryable
    assert!((app.world().get::<Signal<f32>>(sig_f32).unwrap().value - 1.0).abs() < f32::EPSILON);
    assert!(!app.world().get::<Signal<bool>>(sig_bool).unwrap().value);
    assert_eq!(
        app.world().get::<Signal<usize>>(sig_usize).unwrap().value,
        42
    );

    // Mutating one should not affect the others
    app.world_mut().commands().set_signal(sig_bool, true);
    app.world_mut().flush();

    assert!(app.world().get::<Signal<bool>>(sig_bool).unwrap().value);
    assert!((app.world().get::<Signal<f32>>(sig_f32).unwrap().value - 1.0).abs() < f32::EPSILON);
    assert_eq!(
        app.world().get::<Signal<usize>>(sig_usize).unwrap().value,
        42
    );
}

#[test]
fn test_signal_multiple_changes() {
    let mut app = setup_test_app();
    let sig = app.world_mut().spawn(Signal::new(0_usize)).id();

    // Set multiple changing values
    for i in 1_usize..=5 {
        app.world_mut().commands().set_signal(sig, i);
        app.world_mut().flush();
    }

    let val = app.world().get::<Signal<usize>>(sig).unwrap().value;
    assert_eq!(val, 5, "Signal should hold the last set value");
}
