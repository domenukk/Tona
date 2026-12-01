use bevy::{ecs::system::RunSystemOnce, prelude::*};
use vut::{FocusManager, OnBlur, OnFocus, TabIndex, VutPlugin};

#[derive(Component, Default)]
struct FocusTracker {
    focused: bool,
}

#[test]
fn test_focus_routing() {
    let mut app = App::new();

    app.add_plugins(MinimalPlugins);
    app.add_plugins(VutPlugin);
    app.init_resource::<ButtonInput<KeyCode>>();

    // Spawn 3 mock ui nodes with arbitrary order TabIndex
    let e3 = app
        .world_mut()
        .spawn((Node::default(), TabIndex(3), FocusTracker::default()))
        .id();
    let e1 = app
        .world_mut()
        .spawn((Node::default(), TabIndex(1), FocusTracker::default()))
        .id();
    let e2 = app
        .world_mut()
        .spawn((Node::default(), TabIndex(2), FocusTracker::default()))
        .id();

    app.add_observer(|trigger: On<OnFocus>, mut q: Query<&mut FocusTracker>| {
        if let Ok(mut tr) = q.get_mut(trigger.event().target) {
            tr.focused = true;
        }
    });
    app.add_observer(|trigger: On<OnBlur>, mut q: Query<&mut FocusTracker>| {
        if let Ok(mut tr) = q.get_mut(trigger.event().target) {
            tr.focused = false;
        }
    });

    app.world_mut().flush(); // Flush observers

    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Tab);

    app.world_mut()
        .run_system_once(vut::focus::handle_tab_focus)
        .unwrap();
    app.world_mut().flush();

    let fm = app.world().get_resource::<FocusManager>().unwrap();
    assert_eq!(
        fm.focused_entity,
        Some(e1),
        "First tab should go to TabIndex 1"
    );
    // Observers trigger next frame maybe? No, trigger immediately, but we might need app.update() which we just did.
    assert!(app.world().get::<FocusTracker>(e1).unwrap().focused);

    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .clear();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Tab);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Tab);

    app.world_mut()
        .run_system_once(vut::focus::handle_tab_focus)
        .unwrap();
    app.world_mut().flush();

    let fm2 = app.world().get_resource::<FocusManager>().unwrap();
    assert_eq!(
        fm2.focused_entity,
        Some(e2),
        "Second tab should go to TabIndex 2"
    );
    assert!(
        !app.world().get::<FocusTracker>(e1).unwrap().focused,
        "Element 1 should be blurred"
    );
    assert!(
        app.world().get::<FocusTracker>(e2).unwrap().focused,
        "Element 2 should be focused"
    );
    assert!(
        !app.world().get::<FocusTracker>(e3).unwrap().focused,
        "Element 3 (TabIndex 3) should not be focused after only 2 tab presses"
    );
}
