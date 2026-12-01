use std::sync::{Arc, Mutex};

use audio_engine::commands::AudioCommand;
use bevy::prelude::*;
use vut::{
    drag_drop::{ActiveDrag, DragOver, DroppedOnTarget, make_entity_draggable},
    signals::{OnChange, Signal},
    widgets::{
        encoder::{AutomatedEncoder, Encoder},
        machined_button::{MachinedButtonState, MachinedButtonText},
    },
};
use vut_audio::widgets::{
    arrangement_timeline::GhostCablePayload,
    automation_curve::{
        AutomationCurve, AutomationCurvePopoverMarker, AutomationCurveState, CurvePointView,
        TensionHandleView,
    },
    transport_bar::{TransportBar, TransportBarState},
};

#[test]
fn test_ghost_cable_drop_target() {
    let mut harness = vut_audio::new_audio_test_harness();

    // 1. Spawn a cable source entity with GhostCablePayload
    let payload = GhostCablePayload {
        track_index: 2,
        param_name: Some("Filter Cutoff".into()),
    };
    let source = harness
        .app
        .world_mut()
        .spawn((Node::default(), GlobalTransform::default()))
        .id();
    make_entity_draggable(
        &mut harness.app.world_mut().commands().entity(source),
        payload,
    );
    harness.app.world_mut().flush();

    // 2. Spawn an encoder widget target which registers DropTarget<GhostCablePayload>
    let target = harness.spawn(Encoder::new("Cutoff"));
    harness.tick(1);

    assert!(
        harness
            .app
            .world()
            .get::<vut::drag_drop::DropTarget<GhostCablePayload>>(target)
            .is_some(),
        "Encoder target should have DropTarget<GhostCablePayload>"
    );
    assert!(
        !harness.has::<AutomatedEncoder>(target),
        "Encoder should not be automated prior to cable drop"
    );

    // 3. Simulate interactive drag sequence between source and target
    let location = bevy::picking::pointer::Location {
        target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
            .normalize(Some(Entity::PLACEHOLDER))
            .unwrap(),
        position: Vec2::new(10.0, 10.0),
    };

    // Trigger DragStart on source
    harness
        .app
        .world_mut()
        .entity_mut(source)
        .trigger(|entity| bevy::prelude::PointerDragStart {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                location.clone(),
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            hit: bevy::picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
        });
    harness.app.world_mut().flush();
    assert!(harness.has::<ActiveDrag>(source));

    // Trigger DragEnter on target to activate hover feedback
    harness
        .app
        .world_mut()
        .entity_mut(target)
        .trigger(|entity| bevy::prelude::PointerDragEnter {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                location.clone(),
            ),
            dragged: source,
            button: bevy::picking::pointer::PointerButton::Primary,
            hit: bevy::picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
        });
    harness.app.world_mut().flush();
    assert!(
        harness.has::<DragOver>(target),
        "Target drop active feedback state change (DragOver) should be present during hover"
    );

    // Trigger DragDrop on target
    harness
        .app
        .world_mut()
        .entity_mut(target)
        .trigger(|entity| bevy::prelude::PointerDragDrop {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                location.clone(),
            ),
            dropped: source,
            button: bevy::picking::pointer::PointerButton::Primary,
            hit: bevy::picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
        });

    // Trigger DragEnd on source
    harness
        .app
        .world_mut()
        .entity_mut(source)
        .trigger(|entity| bevy::prelude::PointerDragEnd {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                location,
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            distance: Vec2::ZERO,
        });

    harness.tick(2);

    // 4. Assert active drag components cleared and cable connection automated component attached
    assert!(!harness.has::<DragOver>(target));
    assert!(!harness.has::<ActiveDrag>(source));
    assert!(harness.has::<DroppedOnTarget>(source));

    let automated = harness.get::<AutomatedEncoder>(target);
    assert_eq!(automated.track_index, 2);
    assert_eq!(automated.param_name, "Filter Cutoff");
}

#[test]
fn test_automation_curve_popover() {
    let mut harness = vut_audio::new_audio_test_harness();
    let curve_widget = AutomationCurve::new();
    let curve_entity = harness.spawn(curve_widget);

    harness.tick(2);

    // Initial curve points and tension handles should exist
    let points = harness.query_entities::<CurvePointView>();
    assert_eq!(
        points.len(),
        3,
        "Automation curve default should spawn 3 curve points"
    );
    let tensions = harness.query_entities::<TensionHandleView>();
    assert_eq!(
        tensions.len(),
        2,
        "Automation curve default should spawn 2 tension handles"
    );

    // Popover marker should not be open yet
    let initial_popovers = harness.query_entities::<AutomationCurvePopoverMarker>();
    assert_eq!(initial_popovers.len(), 0);

    // Simulate right-clicking a curve node (point index 1) to open popover modal
    let node_point_entity = points[1];
    harness.simulate_right_click(node_point_entity);
    harness.tick(2);

    // Verify child popover visual entity creation
    let popovers = harness.query_entities::<AutomationCurvePopoverMarker>();
    assert_eq!(
        popovers.len(),
        1,
        "Child popover visual entity should be created upon node click"
    );
    let marker = harness.get::<AutomationCurvePopoverMarker>(popovers[0]);
    assert_eq!(marker.index, 1);

    // Verify curve tension interpolation setting changes
    // Re-query tension handles because render_automation_curve despawns and respawns child handles on state change
    let fresh_tensions = harness.query_entities::<TensionHandleView>();
    let tension_handle = fresh_tensions[0];
    harness.simulate_drag(tension_handle, Vec2::new(0.0, -20.0));
    harness.tick(2);

    let state = harness.get::<AutomationCurveState>(curve_entity);
    assert!(
        state.tensions[0].abs() > 0.0,
        "Tension curve interpolation parameter should update upon tension drag"
    );
}

#[test]
fn test_transport_state() {
    let mut harness = vut_audio::new_audio_test_harness();

    let play_sig = harness.create_signal(false);
    let stop_sig = harness.create_signal(true);

    let emitted_commands = Arc::new(Mutex::new(Vec::<AudioCommand>::new()));
    let cmd_emitter = emitted_commands.clone();

    // Observe changes on play_sig to track transport state transitions
    harness.app.world_mut().commands().entity(play_sig).observe(
        move |trigger: On<OnChange<bool>>, mut query: Query<&mut Signal<bool>>| {
            let playing = trigger.new_value;
            cmd_emitter
                .lock()
                .unwrap()
                .push(AudioCommand::SetTransportPlaying(playing));
            if let Ok(mut stop) = query.get_mut(stop_sig) {
                stop.value = !playing;
            }
        },
    );

    let transport = TransportBar::new().play_bind(play_sig).stop_bind(stop_sig);
    let transport_entity = harness.spawn(transport);
    harness.tick(2);

    assert!(
        harness.has::<TransportBarState>(transport_entity),
        "TransportBarState should be attached"
    );

    // Locate Play button by searching children text labels
    let text_entities = harness.query_entities::<MachinedButtonText>();
    let mut play_button_entity = Entity::PLACEHOLDER;
    let mut stop_button_entity = Entity::PLACEHOLDER;

    for te in text_entities {
        let text = harness.get::<Text>(te);
        if text.0 == "Play" {
            if let Some(child_of) = harness.app.world().get::<ChildOf>(te) {
                play_button_entity = child_of.parent();
            }
        } else if text.0 == "Stop"
            && let Some(child_of) = harness.app.world().get::<ChildOf>(te)
        {
            stop_button_entity = child_of.parent();
        }
    }

    assert_ne!(
        play_button_entity,
        Entity::PLACEHOLDER,
        "Play button should be spawned"
    );
    assert_ne!(
        stop_button_entity,
        Entity::PLACEHOLDER,
        "Stop button should be spawned"
    );

    // 1. Simulate clicking Play button
    harness.simulate_click(play_button_entity);
    harness.tick(2);

    let play_button_state = harness.get::<MachinedButtonState>(play_button_entity);
    assert!(
        play_button_state.is_on,
        "Play button state should transition to on"
    );

    let is_playing = harness
        .signal_value::<bool>(play_sig)
        .expect("play_sig must hold a bool");
    assert!(is_playing, "Play signal state transition should be true");

    // Assert actual transport signal emission
    {
        let cmds = emitted_commands.lock().unwrap();
        let is_playing_cmd = matches!(cmds.last(), Some(AudioCommand::SetTransportPlaying(true)));
        drop(cmds);
        assert!(
            is_playing_cmd,
            "Should emit AudioCommand::SetTransportPlaying(true) when clicking play"
        );
    }

    // 2. Simulate clicking Play button again to toggle stop/pause
    harness.simulate_click(play_button_entity);
    harness.tick(2);

    let is_playing_after_toggle = harness
        .signal_value::<bool>(play_sig)
        .expect("play_sig must hold a bool after toggle");
    assert!(
        !is_playing_after_toggle,
        "Play signal state transition should become false on toggle"
    );

    {
        let cmds = emitted_commands.lock().unwrap();
        let is_stop_cmd = matches!(cmds.last(), Some(AudioCommand::SetTransportPlaying(false)));
        drop(cmds);
        assert!(
            is_stop_cmd,
            "Should emit AudioCommand::SetTransportPlaying(false)"
        );
    }
}
