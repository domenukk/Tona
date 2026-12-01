use bevy::prelude::*;
use vut::{
    Encoder, Fader, Widget,
    signals::Signal,
    widgets::{encoder::EncoderState, fader::FaderState},
};

fn setup_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(vut::persistence::VutPersistencePlugin);

    app
}

#[test]
fn test_fader_interaction() {
    let mut app = setup_test_app();

    let sig_entity = app.world_mut().spawn(Signal::new(0.5_f32)).id();

    let root = app
        .world_mut()
        .spawn((Node::default(), Name::new("Root")))
        .id();

    let env = vut::environment::VutEnvironment::default();

    let fader = Fader::new("Test Fader").min(0.0).max(10.0).bind(sig_entity);

    app.world_mut().commands().entity(root).with_children(|p| {
        fader.spawn(p, &env);
    });

    app.world_mut().flush();

    let children = app.world().get::<Children>(root).unwrap();
    let fader_entity = children[0];

    // Manually insert ComputedNode to bypass layout engine dependency
    app.world_mut()
        .entity_mut(fader_entity)
        .insert(ComputedNode::default());

    let state = app.world().get::<FaderState>(fader_entity).unwrap();
    assert!((state.current - 0.0).abs() < f32::EPSILON); // Faders default to min!
    assert!((state.min - 0.0).abs() < f32::EPSILON);
    assert!((state.max - 10.0).abs() < f32::EPSILON);

    // ComputedNode is default, so size is 0 and max(1.0) -> height = 1.0
    let height = 1.0;

    app.world_mut()
        .entity_mut(fader_entity)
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
            distance: Vec2::new(0.0, height / 2.0),
            delta: Vec2::new(0.0, -height / 2.0),
        });

    // Need to flush queued commands from the observer (like set_signal)!
    app.world_mut().flush();

    let state = app.world().get::<FaderState>(fader_entity).unwrap();
    // Start at 0, delta was height/2, so we should be at exactly 50% = 5.0
    assert!(
        (state.current - 5.0).abs() < 0.01,
        "Fader value not updated correctly, got {}",
        state.current
    );

    let sig = app.world().get::<Signal<f32>>(sig_entity).unwrap();
    assert!(
        (sig.value - 5.0).abs() < 0.01,
        "Fader signal not updated correctly"
    );
}

#[test]
fn test_encoder_interaction() {
    let mut app = setup_test_app();

    let sig_entity = app.world_mut().spawn(Signal::new(0.5_f32)).id();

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

    // drag up (delta.y is negative in screen space = positive value change)
    // The encoder uses FULL_RANGE_TRAVEL_PX = 220 with time-based acceleration,
    // so we need a large drag to saturate to max.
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

    let state = app.world().get::<EncoderState>(encoder_entity).unwrap();
    // With 500px drag, the acceleration formula will push well past max=10.0,
    // so clamping should bring us to exactly 10.0.
    assert!(
        (state.current - 10.0).abs() < f32::EPSILON,
        "Encoder value should be clamped to max=10.0, got {}",
        state.current
    );

    let sig = app.world().get::<Signal<f32>>(sig_entity).unwrap();
    assert!(
        (sig.value - 10.0).abs() < f32::EPSILON,
        "Encoder signal not updated correctly, got {}",
        sig.value
    );
}

#[test]
fn test_fader_interaction_zoomed() {
    let mut app = setup_test_app();
    app.world_mut().insert_resource(UiScale(2.0));

    let sig_entity = app.world_mut().spawn(Signal::new(0.5_f32)).id();
    let root = app
        .world_mut()
        .spawn((Node::default(), Name::new("Root")))
        .id();
    let env = vut::environment::VutEnvironment::default();

    let fader = Fader::new("Test Fader Zoomed")
        .min(0.0)
        .max(10.0)
        .bind(sig_entity);

    app.world_mut().commands().entity(root).with_children(|p| {
        fader.spawn(p, &env);
    });

    app.world_mut().flush();

    let children = app.world().get::<Children>(root).unwrap();
    let fader_entity = children[0];

    // For testing, faking physical pixel size
    app.world_mut()
        .entity_mut(fader_entity)
        .insert(ComputedNode::default()); // Default is height 0 -> max(1.0) -> height = 1.0

    let logical_drag_y: f32 = -0.5;

    app.world_mut()
        .entity_mut(fader_entity)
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
            distance: Vec2::new(0.0, logical_drag_y.abs()),
            delta: Vec2::new(0.0, logical_drag_y),
        });

    app.world_mut().flush();

    let state = app.world().get::<FaderState>(fader_entity).unwrap();

    // logic: new_val = 0.0 + (- (-0.5 * 2.0) / 1.0) * (10.0 - 0.0)
    // new_val = (1.0 / 1.0) * 10 = 10.0
    assert!(
        (state.current - 10.0).abs() < 0.01,
        "Fader zoomed value not updated correctly, got {}",
        state.current
    );
}
