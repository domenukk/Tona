//! Regression tests for the "adjusting a knob also drags the node" bug.
//!
//! Nodes in the graph editor can be dragged by their header/body, but the body
//! also hosts interactive widgets (knobs, sliders, toggles). Historically,
//! pressing such a widget would *also* start a node drag because both the widget
//! and the node body reported `Interaction::Pressed`. The fix disambiguates
//! using the topmost `bevy_picking` hit (`HoverMap`): a node drag starts only
//! when the header or the empty body background is the topmost hit -- never when
//! an interactive child widget is on top.
//!
//! These tests drive the real `handle_interactions` system and populate the
//! `HoverMap` directly (its inner map and `HitData` fields are public), so the
//! discrimination is exercised end to end without a live GPU/window.

use bevy::{
    camera::{ComputedCameraValues, RenderTargetInfo, Viewport},
    prelude::*,
    render::mesh::skinning::SkinnedMeshInverseBindposes,
    window::{PrimaryWindow, WindowResolution},
};
use tonarack::ui::{editor::GraphEditorWorld, widgets::node::spawn_node_shell};
use vut::Interaction;

/// Builds a minimal headless app wired up for `handle_interactions`, containing
/// a graph world, camera, primary window and a single node spawned via
/// `spawn_node_shell`.
///
/// Returns `(app, node_root, header, content, window)` where `node_root` is the
/// `NodeViewport` body entity, `header` is its `NodeHeader` child, and `content`
/// is the node's content container (a good place to attach a fake widget).
fn setup_single_node_app() -> (App, Entity, Entity, Entity, Entity) {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.add_plugins(TransformPlugin);
    app.add_plugins(bevy::camera::CameraPlugin);

    app.insert_resource(bevy::picking::hover::HoverMap::default());
    app.insert_resource(bevy::picking::pointer::PointerMap::default());
    app.insert_resource(bevy::prelude::PointerState::default());

    app.add_plugins(bevy::text::TextPlugin);
    app.init_resource::<bevy::prelude::GizmoConfigStore>();
    app.add_systems(Update, |mut q: Query<&mut ViewVisibility>| {
        for mut v in &mut q {
            v.set(Box::new(ViewVisibility::default())).unwrap();
        }
    });

    app.init_resource::<Time>();
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Font>();
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<SkinnedMeshInverseBindposes>();
    app.init_resource::<bevy::prelude::ManualTextureViews>();

    app.add_message::<bevy::window::WindowEvent>();
    app.add_message::<bevy::input::mouse::MouseMotion>();
    app.add_message::<bevy::input::mouse::MouseButtonInput>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<bevy::input::touch::TouchInput>();
    app.add_message::<bevy::window::CursorMoved>();
    app.add_message::<bevy::picking::pointer::PointerInput>();
    app.add_message::<bevy::picking::backend::PointerHits>();
    app.add_message::<tonarack::audio::persistence::SaveGraphEvent>();
    app.add_message::<tonarack::audio::persistence::LoadGraphEvent>();
    app.add_message::<tonarack::core::events::AppEvent>();
    app.add_message::<bevy::input::gestures::PinchGesture>();

    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<tonarack::core::module::ModuleRegistry>();
    app.add_systems(Update, tonarack::ui::interaction::handle_interactions);
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);

    app.world_mut().spawn((
        GraphEditorWorld,
        Node::default(),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));
    app.update();

    app.world_mut().spawn((
        Window {
            title: "Test Window".into(),
            resolution: WindowResolution::new(800, 600),
            ..default()
        },
        PrimaryWindow,
    ));
    let projection = bevy::math::proj::orthographic(0.0, 800.0, 0.0, 600.0, 0.0, 1000.0);
    app.world_mut().spawn((
        Camera2d,
        Camera {
            viewport: Some(Viewport {
                physical_position: UVec2::ZERO,
                physical_size: UVec2::new(800, 600),
                ..default()
            }),
            computed: ComputedCameraValues {
                clip_from_view: projection,
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(800, 600),
                    ..default()
                }),
                ..default()
            },
            ..default()
        },
        GlobalTransform::default(),
        Transform::from_xyz(0.0, 0.0, 500.0),
        tonarack::ui::editor::GraphCamera,
    ));
    app.update();

    let world_entity = {
        let world = app.world_mut();
        world
            .query_filtered::<Entity, With<GraphEditorWorld>>()
            .single(world)
            .unwrap()
    };
    let asset_server = app.world().resource::<AssetServer>().clone();
    let mut commands = app.world_mut().commands();
    let node_ui = spawn_node_shell(
        &mut commands,
        &asset_server,
        "Test Node",
        Vec2::new(100.0, 100.0),
    );
    let node_entity = node_ui.root;
    let content_entity = node_ui.content;
    commands.entity(world_entity).add_child(node_entity);
    commands
        .entity(node_entity)
        .insert(tonarack::audio::graph::NodeId::default());
    app.update();

    // Locate the header (NodeHeader child of the node root).
    let mut header_entity = Entity::PLACEHOLDER;
    {
        let world = app.world_mut();
        let mut query = world.query::<(Entity, &Children)>();
        for (e, children) in query.iter(world) {
            if e == node_entity {
                for child in children {
                    if world
                        .get::<tonarack::ui::widgets::node::NodeHeader>(*child)
                        .is_some()
                    {
                        header_entity = *child;
                        break;
                    }
                }
            }
        }
    }
    assert!(
        header_entity != Entity::PLACEHOLDER,
        "Node Header not found"
    );

    let window_entity = app
        .world_mut()
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(app.world_mut())
        .unwrap();

    (
        app,
        node_entity,
        header_entity,
        content_entity,
        window_entity,
    )
}

/// Overwrites the `HoverMap` so that, for the mouse pointer, each `(entity,
/// depth)` pair becomes a hit. Smaller depth = nearer = visually on top.
fn set_hover_hits(app: &mut App, hits: &[(Entity, f32)]) {
    use bevy::{
        ecs::entity::EntityHashMap,
        picking::{backend::HitData, hover::HoverMap, pointer::PointerId},
    };
    let mut inner: EntityHashMap<HitData> = EntityHashMap::default();
    for (entity, depth) in hits {
        inner.insert(
            *entity,
            HitData {
                camera: Entity::PLACEHOLDER,
                depth: *depth,
                position: None,
                normal: None,
                extra: None,
            },
        );
    }
    let mut hover_map = HoverMap::default();
    hover_map.insert(PointerId::Mouse, inner);
    app.insert_resource(hover_map);
}

/// Simulates a left-button press followed by a cursor move over `window`.
fn press_and_move(app: &mut App, window: Entity) {
    use bevy::{
        input::mouse::{MouseButtonInput, MouseMotion},
        window::CursorMoved,
    };

    if let Some(mut w) = app.world_mut().get_mut::<Window>(window) {
        w.set_cursor_position(Some(Vec2::new(150.0, 112.0)));
    }
    app.world_mut().write_message(CursorMoved {
        window,
        position: Vec2::new(150.0, 112.0),
        delta: None,
    });
    app.update();

    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: bevy::input::ButtonState::Pressed,
        window,
    });
    app.update();

    if let Some(mut w) = app.world_mut().get_mut::<Window>(window) {
        w.set_cursor_position(Some(Vec2::new(200.0, 132.0)));
    }
    app.world_mut().write_message(MouseMotion {
        delta: Vec2::new(50.0, 20.0),
    });
    app.update();
}

/// When an interactive widget is the topmost picking hit, pressing it must NOT
/// start a node drag even though the press physically lands within the node body
/// (whose `Interaction` is therefore also `Pressed`).
#[test]
fn test_widget_press_does_not_drag_node() {
    let (mut app, node_entity, _header, content_entity, window_entity) = setup_single_node_app();

    // Attach a fake interactive widget inside the node's content container.
    let widget = app
        .world_mut()
        .spawn((
            Node::default(),
            Interaction::Pressed,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .set_parent_in_place(content_entity)
        .id();
    app.update();

    // The node body is "pressed" too (the click is within its bounds), but the
    // widget sits visually on top (smaller depth).
    if let Some(mut i) = app.world_mut().get_mut::<Interaction>(node_entity) {
        *i = Interaction::Pressed;
    }
    set_hover_hits(&mut app, &[(widget, 1.0), (node_entity, 5.0)]);

    press_and_move(&mut app, window_entity);

    let state = app
        .world()
        .resource::<tonarack::ui::interaction::InteractionState>();
    assert_eq!(
        state.dragging_node, None,
        "Pressing a widget on top of the node body must NOT start a node drag (got {:?})",
        state.dragging_node
    );
}

/// Complementary test: pressing the node header (topmost hit) must still start a
/// node drag. Guards against the discrimination logic becoming so strict that
/// legitimate header drags stop working.
#[test]
fn test_header_press_drags_node_via_picking() {
    let (mut app, node_entity, header_entity, _content, window_entity) = setup_single_node_app();

    if let Some(mut i) = app.world_mut().get_mut::<Interaction>(header_entity) {
        *i = Interaction::Pressed;
    }
    set_hover_hits(&mut app, &[(header_entity, 1.0)]);

    press_and_move(&mut app, window_entity);

    let state = app
        .world()
        .resource::<tonarack::ui::interaction::InteractionState>();
    assert_eq!(
        state.dragging_node,
        Some(node_entity),
        "Pressing the node header (topmost hit) must start dragging that node"
    );
}
