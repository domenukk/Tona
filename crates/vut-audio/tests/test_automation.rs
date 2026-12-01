use bevy::prelude::*;
use vut::{
    Encoder, Interaction, Widget,
    signals::Signal,
    widgets::encoder::{AutomatedEncoder, EncoderState},
};
use vut_audio::widgets::arrangement_timeline::{
    ArrangementTimelineState, AutomationCanvasMarker, AutomationPointMarker, AutomationRecordMode,
    PlaybackPosition, TimelineTrackMetadata,
};

fn setup_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins((
        bevy::input::InputPlugin,
        vut::persistence::VutPersistencePlugin,
        vut_audio::VutAudioPlugin,
    ));
    app
}

fn setup_automated_encoder(app: &mut App, mode: AutomationRecordMode) -> Entity {
    let sig_entity = app.world_mut().spawn(Signal::new(0.5_f32)).id();

    app.world_mut().spawn(ArrangementTimelineState {
        tracks: vec![TimelineTrackMetadata {
            name: "Track 1".to_string(),
            automation_mode: mode,
            is_automation_armed: true,
            ..default()
        }],
        ..default()
    });

    let root = app
        .world_mut()
        .spawn((Node::default(), Name::new("Root")))
        .id();
    let env = vut::environment::VutEnvironment::default();
    let encoder = Encoder::new("Test Encoder")
        .min(0.0)
        .max(10.0)
        .bind(sig_entity);

    app.world_mut().commands().entity(root).with_children(|p| {
        encoder.spawn(p, &env);
    });

    app.world_mut().flush();

    let children = app.world().get::<Children>(root).unwrap();
    let encoder_entity = children[0];
    app.world_mut()
        .entity_mut(encoder_entity)
        .insert(ComputedNode::default());

    app.world_mut()
        .entity_mut(encoder_entity)
        .insert(AutomatedEncoder {
            color: Color::srgb(0.2, 0.6, 0.8),
            track_index: 0,
            param_name: "Volume".to_string(),
            amount: 1.0,
        });

    encoder_entity
}

#[test]
fn test_encoder_touch_mode() {
    let mut app = setup_test_app();
    let encoder_entity = setup_automated_encoder(&mut app, AutomationRecordMode::Touch);

    // Initial value is 0.0 (default min)
    let state = app.world().get::<EncoderState>(encoder_entity).unwrap();
    assert!((state.current - 0.0).abs() < f32::EPSILON);

    // 1. Drag Start
    app.world_mut()
        .entity_mut(encoder_entity)
        .trigger(|entity| bevy::prelude::PointerDragStart {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                bevy::picking::pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            hit: bevy::picking::backend::HitData {
                camera: Entity::PLACEHOLDER,
                depth: 0.0,
                position: None,
                normal: None,
                extra: None,
            },
        });
    app.world_mut().flush();

    // 2. Drag to change value
    // Drag distance large enough to saturate the encoder (FULL_RANGE_TRAVEL_PX = 220).
    let drag_px = 500.0;
    app.world_mut()
        .entity_mut(encoder_entity)
        .trigger(|entity| bevy::prelude::PointerDrag {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                bevy::picking::pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            distance: Vec2::new(0.0, drag_px),
            delta: Vec2::new(0.0, -drag_px),
        });
    app.world_mut().flush();

    // Verify value changed (should be 10.0 as in test_encoder_interaction)
    let state = app.world().get::<EncoderState>(encoder_entity).unwrap();
    assert!((state.current - 10.0).abs() < f32::EPSILON);

    // 3. Drag End
    app.world_mut()
        .entity_mut(encoder_entity)
        .trigger(|entity| bevy::prelude::PointerDragEnd {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                bevy::picking::pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            distance: Vec2::new(0.0, drag_px),
        });
    app.world_mut().flush();

    // Verify value restored to 0.0!
    let state = app.world().get::<EncoderState>(encoder_entity).unwrap();
    assert!(
        (state.current - 0.0).abs() < f32::EPSILON,
        "Value should be restored in Touch mode"
    );
}

#[test]
fn test_encoder_latch_mode() {
    let mut app = setup_test_app();
    let encoder_entity = setup_automated_encoder(&mut app, AutomationRecordMode::Latch);

    // Initial value is 0.0 (default min)
    let state = app.world().get::<EncoderState>(encoder_entity).unwrap();
    assert!((state.current - 0.0).abs() < f32::EPSILON);

    // 1. Drag Start
    app.world_mut()
        .entity_mut(encoder_entity)
        .trigger(|entity| bevy::prelude::PointerDragStart {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                bevy::picking::pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            hit: bevy::picking::backend::HitData {
                camera: Entity::PLACEHOLDER,
                depth: 0.0,
                position: None,
                normal: None,
                extra: None,
            },
        });
    app.world_mut().flush();

    // 2. Drag to change value
    // Drag distance large enough to saturate the encoder (FULL_RANGE_TRAVEL_PX = 220).
    let drag_px = 500.0;
    app.world_mut()
        .entity_mut(encoder_entity)
        .trigger(|entity| bevy::prelude::PointerDrag {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                bevy::picking::pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            distance: Vec2::new(0.0, drag_px),
            delta: Vec2::new(0.0, -drag_px),
        });
    app.world_mut().flush();

    // Verify value changed
    let state = app.world().get::<EncoderState>(encoder_entity).unwrap();
    assert!((state.current - 10.0).abs() < f32::EPSILON);

    // 3. Drag End
    app.world_mut()
        .entity_mut(encoder_entity)
        .trigger(|entity| bevy::prelude::PointerDragEnd {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                bevy::picking::pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            distance: Vec2::new(0.0, drag_px),
        });
    app.world_mut().flush();

    // Verify value stays at 10.0!
    let state = app.world().get::<EncoderState>(encoder_entity).unwrap();
    assert!(
        (state.current - 10.0).abs() < f32::EPSILON,
        "Value should be retained in Latch mode"
    );
}

#[test]
fn test_encoder_write_mode() {
    let mut app = setup_test_app();
    let encoder_entity = setup_automated_encoder(&mut app, AutomationRecordMode::Write);

    // Initial value is 0.0 (default min)
    let state = app.world().get::<EncoderState>(encoder_entity).unwrap();
    assert!((state.current - 0.0).abs() < f32::EPSILON);

    // 1. Drag Start
    app.world_mut()
        .entity_mut(encoder_entity)
        .trigger(|entity| bevy::prelude::PointerDragStart {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                bevy::picking::pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            hit: bevy::picking::backend::HitData {
                camera: Entity::PLACEHOLDER,
                depth: 0.0,
                position: None,
                normal: None,
                extra: None,
            },
        });
    app.world_mut().flush();

    // 2. Drag to change value
    // Drag distance large enough to saturate the encoder (FULL_RANGE_TRAVEL_PX = 220).
    let drag_px = 500.0;
    app.world_mut()
        .entity_mut(encoder_entity)
        .trigger(|entity| bevy::prelude::PointerDrag {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                bevy::picking::pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            distance: Vec2::new(0.0, drag_px),
            delta: Vec2::new(0.0, -drag_px),
        });
    app.world_mut().flush();

    // Verify value changed
    let state = app.world().get::<EncoderState>(encoder_entity).unwrap();
    assert!((state.current - 10.0).abs() < f32::EPSILON);

    // 3. Drag End
    app.world_mut()
        .entity_mut(encoder_entity)
        .trigger(|entity| bevy::prelude::PointerDragEnd {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                bevy::picking::pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            distance: Vec2::new(0.0, drag_px),
        });
    app.world_mut().flush();

    // Verify value stays at 10.0!
    let state = app.world().get::<EncoderState>(encoder_entity).unwrap();
    assert!(
        (state.current - 10.0).abs() < f32::EPSILON,
        "Value should be retained in Write mode"
    );
}

#[test]
fn test_motorized_encoder() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);

    app.world_mut().spawn((
        ArrangementTimelineState {
            tracks: vec![TimelineTrackMetadata {
                name: "Track 1".to_string(),
                automation_mode: AutomationRecordMode::Read,
                is_automation_armed: false,
                ..default()
            }],
            ..default()
        },
        PlaybackPosition(0.5),
    ));

    let canvas_entity = app
        .world_mut()
        .spawn((
            AutomationCanvasMarker { track_index: 0 },
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                ..default()
            },
            ComputedNode::default(),
        ))
        .id();

    let p1 = app
        .world_mut()
        .spawn((
            AutomationPointMarker,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(100.0),
                ..default()
            },
        ))
        .id();

    let p2 = app
        .world_mut()
        .spawn((
            AutomationPointMarker,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(100.0),
                top: Val::Px(0.0),
                ..default()
            },
        ))
        .id();

    app.world_mut()
        .entity_mut(canvas_entity)
        .add_children(&[p1, p2]);

    let encoder_entity = app
        .world_mut()
        .spawn((
            EncoderState {
                min: 0.0,
                max: 10.0,
                current: 0.0,
                state_key: None,
            },
            AutomatedEncoder {
                track_index: 0,
                param_name: "Volume".to_string(),
                color: Color::WHITE,
                amount: 1.0,
            },
            Interaction::None,
        ))
        .id();

    app.add_systems(Update, vut_audio::update_motorized_encoders);
    app.update();

    let state = app.world().get::<EncoderState>(encoder_entity).unwrap();
    assert!(
        (state.current - 5.0).abs() < f32::EPSILON,
        "Value should be interpolated to 5.0"
    );
}
