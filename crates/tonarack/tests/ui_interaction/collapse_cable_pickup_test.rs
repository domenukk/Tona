//! Regression tests verifying that minimizing/re-maximizing a wired node,
//! dragging a collapsed node's header near cable anchors, or pressing node UI
//! buttons near ports never accidentally detaches or picks up cables.

use bevy::{
    camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo, Viewport},
    ecs::entity::EntityHashMap,
    picking::{
        backend::HitData,
        hover::HoverMap,
        pointer::{PointerId, PointerMap},
    },
    prelude::*,
    render::mesh::skinning::SkinnedMeshInverseBindposes,
    ui::UiGlobalTransform,
    window::{PrimaryWindow, WindowResolution},
};
use tonarack::{
    audio::graph::{AudioGraph, DataType, NodeId, Wire},
    ui::{
        editor::{CableCamera, GraphCamera, GraphEditorWorld},
        interaction::{InteractionMode, InteractionState, handle_interactions},
        widgets::{
            cables_3d::PortVisualMap,
            node::{
                CollapseToggle, NodeBody, NodeCollapsed, NodeHeader, handle_collapse_toggle,
                spawn_node_shell, sync_node_collapse_button_text, update_node_collapse_visuals,
            },
            port_visual_map::update_port_visual_map,
            ports::{Port, PortCircle, SpawnPortParams, spawn_port},
        },
    },
};
use vut::Interaction;

struct WiredNodeFixture {
    app: App,
    src_root: Entity,
    src_header: Entity,
    src_body: Entity,
    src_toggle: Entity,
    src_out_port: Entity,
    src_node_id: NodeId,
    dst_node_id: NodeId,
    upstream_node_id: NodeId,
}

const VIEWPORT_W: u32 = 800;
const VIEWPORT_H: u32 = 600;
const NODE_TOP_LEFT: Vec2 = Vec2::new(100.0, 100.0);
const NODE_W: f32 = 200.0;
const COLLAPSED_NODE_H: f32 = 30.0;
const EXPANDED_NODE_H: f32 = 140.0;
/// Collapse toggle (`24x24`) sits `10px` + `1.5px` border from the right edge of the `30px` header.
const COLLAPSE_TOGGLE_CENTER: Vec2 = Vec2::new(
    NODE_TOP_LEFT.x + NODE_W - 23.5,
    NODE_TOP_LEFT.y + COLLAPSED_NODE_H * 0.5,
);
/// Expanded output port circle below the header on the right edge of the card.
const EXPANDED_OUT_PORT_POS: Vec2 =
    Vec2::new(NODE_TOP_LEFT.x + NODE_W - 14.0, NODE_TOP_LEFT.y + 52.0);
/// Expanded input port circle below the header on the left edge of the card.
const EXPANDED_IN_PORT_POS: Vec2 = Vec2::new(NODE_TOP_LEFT.x + 14.0, NODE_TOP_LEFT.y + 52.0);

fn build_fixture(collapse_runs_before_interactions: bool) -> WiredNodeFixture {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        TransformPlugin,
        bevy::camera::CameraPlugin,
        bevy::text::TextPlugin,
        tonarack::audio::graph::AudioGraphPlugin,
    ));

    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.init_resource::<Time>();
    app.init_resource::<HoverMap>();
    app.init_resource::<PointerMap>();
    app.init_resource::<PointerState>();
    app.init_resource::<GizmoConfigStore>();
    app.init_resource::<bevy::render::texture::ManualTextureViews>();
    app.init_resource::<InteractionState>();
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<tonarack::core::module::ModuleRegistry>();
    app.init_resource::<PortVisualMap>();
    app.init_resource::<UiScale>();

    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Font>();
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_asset::<SkinnedMeshInverseBindposes>();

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

    if collapse_runs_before_interactions {
        app.add_systems(
            Update,
            (
                handle_collapse_toggle,
                ApplyDeferred,
                update_node_collapse_visuals,
                sync_node_collapse_button_text,
                handle_interactions,
            )
                .chain(),
        );
    } else {
        app.add_systems(
            Update,
            (
                handle_interactions,
                handle_collapse_toggle,
                ApplyDeferred,
                update_node_collapse_visuals,
                sync_node_collapse_button_text,
            )
                .chain(),
        );
    }
    app.add_systems(PostUpdate, update_port_visual_map);

    app.world_mut().spawn((
        GraphEditorWorld,
        Node::default(),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::Visible,
        InheritedVisibility::VISIBLE,
        ViewVisibility::default(),
    ));
    app.world_mut().spawn((
        Window {
            title: "Collapse Cable Test".into(),
            resolution: WindowResolution::new(VIEWPORT_W, VIEWPORT_H),
            ..default()
        },
        PrimaryWindow,
    ));

    // Camera with identity screen-to-world projection centered on the 800x600 viewport.
    let mut ortho = OrthographicProjection::default_2d();
    ortho.update(VIEWPORT_W as f32, VIEWPORT_H as f32);
    let cam_transform =
        Transform::from_xyz(VIEWPORT_W as f32 * 0.5, VIEWPORT_H as f32 * 0.5, 500.0);
    app.world_mut().spawn((
        Camera2d,
        Camera {
            viewport: Some(Viewport {
                physical_position: UVec2::ZERO,
                physical_size: UVec2::new(VIEWPORT_W, VIEWPORT_H),
                ..default()
            }),
            computed: ComputedCameraValues {
                clip_from_view: bevy::camera::CameraProjection::get_clip_from_view(&ortho),
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(VIEWPORT_W, VIEWPORT_H),
                    ..default()
                }),
                ..default()
            },
            ..default()
        },
        Projection::Orthographic(ortho),
        cam_transform,
        GlobalTransform::from(cam_transform),
        GraphCamera,
        CableCamera,
    ));

    let world_entity = app
        .world_mut()
        .query_filtered::<Entity, With<GraphEditorWorld>>()
        .single(app.world())
        .expect("GraphEditorWorld");

    let upstream_node_id = NodeId::new();
    let src_node_id = NodeId::new();
    let dst_node_id = NodeId::new();

    let asset_server = app.world().resource::<AssetServer>().clone();
    let mut commands = app.world_mut().commands();
    let src_ui = spawn_node_shell(&mut commands, &asset_server, "Oscillator", NODE_TOP_LEFT);
    commands.entity(world_entity).add_child(src_ui.root);
    commands.entity(src_ui.root).insert((
        src_node_id,
        UiGlobalTransform::from(bevy::math::Affine2::from_translation(
            NODE_TOP_LEFT + Vec2::new(NODE_W * 0.5, EXPANDED_NODE_H * 0.5),
        )),
        ComputedNode {
            size: Vec2::new(NODE_W, EXPANDED_NODE_H),
            inverse_scale_factor: 1.0,
            ..default()
        },
    ));
    spawn_port(
        &mut commands,
        SpawnPortParams {
            asset_server: &asset_server,
            parent: src_ui.inputs,
            pin_id: "in",
            data_type: DataType::Audio,
            is_input: true,
            is_required: false,
            documentation: "Audio in",
            node_id: src_node_id,
        },
    );
    spawn_port(
        &mut commands,
        SpawnPortParams {
            asset_server: &asset_server,
            parent: src_ui.outputs,
            pin_id: "out",
            data_type: DataType::Audio,
            is_input: false,
            is_required: false,
            documentation: "Audio out",
            node_id: src_node_id,
        },
    );
    app.world_mut().flush();

    // Wire both input and output cables on `src_node_id`.
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        graph.wires.push(Wire {
            source_node: upstream_node_id,
            source_pin: "out".to_string(),
            target_node: src_node_id,
            target_pin: "in".to_string(),
        });
        graph.wires.push(Wire {
            source_node: src_node_id,
            source_pin: "out".to_string(),
            target_node: dst_node_id,
            target_pin: "in".to_string(),
        });
    }

    let src_header = app
        .world_mut()
        .query_filtered::<Entity, With<NodeHeader>>()
        .single(app.world())
        .expect("NodeHeader");
    let src_body = app
        .world_mut()
        .query_filtered::<Entity, With<NodeBody>>()
        .single(app.world())
        .expect("NodeBody");
    let src_toggle = app
        .world_mut()
        .query_filtered::<Entity, With<CollapseToggle>>()
        .single(app.world())
        .expect("CollapseToggle");

    let mut src_in_port = Entity::PLACEHOLDER;
    let mut src_out_port = Entity::PLACEHOLDER;
    {
        let mut q = app.world_mut().query::<(Entity, &Port)>();
        for (e, p) in q.iter(app.world()) {
            if p.node_id == src_node_id && p.pin_id == "in" {
                src_in_port = e;
            } else if p.node_id == src_node_id && p.pin_id == "out" {
                src_out_port = e;
            }
        }
    }
    assert_ne!(src_in_port, Entity::PLACEHOLDER);
    assert_ne!(src_out_port, Entity::PLACEHOLDER);

    // Populate realistic UI transforms on the ports and their PortCircle children.
    set_port_layout_pos(&mut app, src_in_port, EXPANDED_IN_PORT_POS);
    set_port_layout_pos(&mut app, src_out_port, EXPANDED_OUT_PORT_POS);

    app.update();

    WiredNodeFixture {
        app,
        src_root: src_ui.root,
        src_header,
        src_body,
        src_toggle,
        src_out_port,
        src_node_id,
        dst_node_id,
        upstream_node_id,
    }
}

fn set_port_layout_pos(app: &mut App, port_entity: Entity, screen_pos: Vec2) {
    let ugt = UiGlobalTransform::from(bevy::math::Affine2::from_translation(screen_pos));
    let cn = ComputedNode {
        size: Vec2::new(40.0, 20.0),
        inverse_scale_factor: 1.0,
        ..default()
    };
    app.world_mut().entity_mut(port_entity).insert((ugt, cn));

    let mut stack = vec![port_entity];
    let mut circles = Vec::new();
    while let Some(e) = stack.pop() {
        if app.world().get::<PortCircle>(e).is_some() {
            circles.push(e);
        }
        if let Some(children) = app.world().get::<Children>(e) {
            stack.extend(children.iter());
        }
    }
    for c in circles {
        app.world_mut().entity_mut(c).insert((
            ugt,
            ComputedNode {
                size: Vec2::new(12.0, 12.0),
                inverse_scale_factor: 1.0,
                ..default()
            },
        ));
    }
}

fn sync_node_box_for_collapse_state(app: &mut App, root: Entity) {
    let is_collapsed = app.world().get::<NodeCollapsed>(root).is_some();
    let h = if is_collapsed {
        COLLAPSED_NODE_H
    } else {
        EXPANDED_NODE_H
    };
    app.world_mut().entity_mut(root).insert((
        UiGlobalTransform::from(bevy::math::Affine2::from_translation(
            NODE_TOP_LEFT + Vec2::new(NODE_W * 0.5, h * 0.5),
        )),
        ComputedNode {
            size: Vec2::new(NODE_W, h),
            inverse_scale_factor: 1.0,
            ..default()
        },
    ));
}

fn set_hover_map(app: &mut App, hits: &[(Entity, f32)]) {
    let cam = app
        .world_mut()
        .query_filtered::<Entity, With<GraphCamera>>()
        .single(app.world())
        .expect("GraphCamera");
    let mut map = app.world_mut().resource_mut::<HoverMap>();
    map.0.clear();
    let mut inner: EntityHashMap<HitData> = EntityHashMap::default();
    for &(entity, depth) in hits {
        inner.insert(
            entity,
            HitData {
                camera: cam,
                depth,
                position: None,
                normal: None,
                extra: None,
            },
        );
    }
    map.insert(PointerId::Mouse, inner);
}

fn set_cursor(app: &mut App, pos: Vec2) {
    if let Some(mut win) = app
        .world_mut()
        .query_filtered::<&mut Window, With<PrimaryWindow>>()
        .iter_mut(app.world_mut())
        .next()
    {
        win.set_cursor_position(Some(pos));
    }
    app.world_mut()
        .resource_mut::<InteractionState>()
        .cursor_pos = pos;
}

fn press_left_click(app: &mut App, pos: Vec2, target: Entity, hover_hits: &[(Entity, f32)]) {
    set_cursor(app, pos);
    set_hover_map(app, hover_hits);
    *app.world_mut().get_mut::<Interaction>(target).unwrap() = Interaction::Pressed;
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.clear();
    mouse.press(MouseButton::Left);
    app.update();
}

fn release_left_click(app: &mut App, pos: Vec2, target: Entity, hover_hits: &[(Entity, f32)]) {
    set_cursor(app, pos);
    set_hover_map(app, hover_hits);
    *app.world_mut().get_mut::<Interaction>(target).unwrap() = Interaction::Hovered;
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.clear_just_pressed(MouseButton::Left);
    mouse.release(MouseButton::Left);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();
}

#[test]
fn minimize_and_remaximize_wired_node_does_not_pick_up_cable() {
    for collapse_before_interactions in [false, true] {
        let mut fx = build_fixture(collapse_before_interactions);
        let initial_wire_count = fx.app.world().resource::<AudioGraph>().wires.len();
        assert_eq!(initial_wire_count, 2);

        // 1. Minimize by clicking CollapseToggle (-).
        press_left_click(
            &mut fx.app,
            COLLAPSE_TOGGLE_CENTER,
            fx.src_toggle,
            &[
                (fx.src_toggle, 0.0),
                (fx.src_header, 1.0),
                (fx.src_root, 2.0),
            ],
        );
        assert!(
            fx.app.world().get::<NodeCollapsed>(fx.src_root).is_some(),
            "Node must collapse on first CollapseToggle press (collapse_before={collapse_before_interactions})"
        );
        assert_eq!(
            fx.app.world().get::<Node>(fx.src_body).unwrap().display,
            Display::None
        );
        assert_eq!(
            fx.app.world().resource::<InteractionState>().mode,
            InteractionMode::Idle,
            "Minimizing must not start wire drag (collapse_before={collapse_before_interactions})"
        );
        assert_eq!(
            fx.app.world().resource::<AudioGraph>().wires.len(),
            initial_wire_count,
            "Minimizing must keep all cables connected"
        );

        // Sync collapsed box layout so PortVisualMap moves output cables onto the collapsed
        // header right edge (~16px from CollapseToggle, inside PORT_CLICK_SNAP_THRESHOLD).
        sync_node_box_for_collapse_state(&mut fx.app, fx.src_root);
        release_left_click(
            &mut fx.app,
            COLLAPSE_TOGGLE_CENTER,
            fx.src_toggle,
            &[
                (fx.src_toggle, 0.0),
                (fx.src_header, 1.0),
                (fx.src_root, 2.0),
            ],
        );
        assert_eq!(
            fx.app.world().resource::<InteractionState>().mode,
            InteractionMode::Idle,
            "Releasing CollapseToggle after minimize must remain Idle"
        );

        // Confirm PortVisualMap actually placed `out` right next to CollapseToggle (within 24px).
        {
            let pvm = fx.app.world().resource::<PortVisualMap>();
            let (out_world, is_in) = *pvm
                .get_port(fx.src_node_id, "out")
                .expect("collapsed output port in PortVisualMap");
            assert!(!is_in);
            let (cam, cam_gt) = fx
                .app
                .world_mut()
                .query_filtered::<(&Camera, &GlobalTransform), With<GraphCamera>>()
                .single(fx.app.world())
                .unwrap();
            let out_screen = cam.world_to_viewport(cam_gt, out_world).unwrap();
            assert!(
                out_screen.distance(COLLAPSE_TOGGLE_CENTER) < 24.0,
                "Test precondition: collapsed output anchor {out_screen:?} must sit within 24px of CollapseToggle {COLLAPSE_TOGGLE_CENTER:?}"
            );
        }

        // 2. Re-maximize by clicking CollapseToggle (+).
        press_left_click(
            &mut fx.app,
            COLLAPSE_TOGGLE_CENTER,
            fx.src_toggle,
            &[
                (fx.src_toggle, 0.0),
                (fx.src_header, 1.0),
                (fx.src_root, 2.0),
            ],
        );
        assert!(
            fx.app.world().get::<NodeCollapsed>(fx.src_root).is_none(),
            "Node must re-expand on second CollapseToggle press (collapse_before={collapse_before_interactions})"
        );
        assert_eq!(
            fx.app.world().get::<Node>(fx.src_body).unwrap().display,
            Display::Flex
        );
        assert_eq!(
            fx.app.world().resource::<InteractionState>().mode,
            InteractionMode::Idle,
            "Re-maximizing must NOT pick up or drag any cable (collapse_before={collapse_before_interactions})"
        );
        assert_eq!(
            fx.app.world().resource::<AudioGraph>().wires.len(),
            initial_wire_count,
            "Re-maximizing must NOT detach any cable (collapse_before={collapse_before_interactions})"
        );

        sync_node_box_for_collapse_state(&mut fx.app, fx.src_root);
        release_left_click(
            &mut fx.app,
            COLLAPSE_TOGGLE_CENTER,
            fx.src_toggle,
            &[
                (fx.src_toggle, 0.0),
                (fx.src_header, 1.0),
                (fx.src_root, 2.0),
            ],
        );
        assert_eq!(
            fx.app.world().resource::<InteractionState>().mode,
            InteractionMode::Idle,
            "Releasing CollapseToggle after re-maximize must NOT enter WiringPending"
        );
        assert_eq!(
            fx.app.world().resource::<AudioGraph>().wires.len(),
            initial_wire_count,
            "All cables must remain connected after full minimize + re-maximize cycle"
        );
        assert!(
            fx.app
                .world()
                .resource::<AudioGraph>()
                .wires
                .iter()
                .any(|w| {
                    w.source_node == fx.src_node_id
                        && w.source_pin == "out"
                        && w.target_node == fx.dst_node_id
                })
                && fx
                    .app
                    .world()
                    .resource::<AudioGraph>()
                    .wires
                    .iter()
                    .any(|w| {
                        w.source_node == fx.upstream_node_id
                            && w.target_node == fx.src_node_id
                            && w.target_pin == "in"
                    }),
            "Both input and output wires must still be intact"
        );

        // 3. Verify clicking the actual expanded output port AFTER re-maximizing still picks up the cable.
        press_left_click(
            &mut fx.app,
            EXPANDED_OUT_PORT_POS,
            fx.src_out_port,
            &[(fx.src_out_port, 0.0), (fx.src_root, 1.0)],
        );
        assert!(
            matches!(
                fx.app.world().resource::<InteractionState>().mode,
                InteractionMode::DraggingWire { .. }
            ),
            "Intentional click on expanded output port must still detach and drag the cable"
        );
    }
}

#[test]
fn minimize_without_hover_map_still_does_not_pick_up_cable() {
    // Even in headless setups where HoverMap is empty, pressing CollapseToggle
    // (Interaction::Pressed) must block port proximity snap on both minimize & re-maximize.
    let mut fx = build_fixture(true);

    // Collapse first
    press_left_click(&mut fx.app, COLLAPSE_TOGGLE_CENTER, fx.src_toggle, &[]);
    sync_node_box_for_collapse_state(&mut fx.app, fx.src_root);
    release_left_click(&mut fx.app, COLLAPSE_TOGGLE_CENTER, fx.src_toggle, &[]);

    assert!(fx.app.world().get::<NodeCollapsed>(fx.src_root).is_some());
    assert_eq!(fx.app.world().resource::<AudioGraph>().wires.len(), 2);

    // Re-expand without HoverMap populated
    press_left_click(&mut fx.app, COLLAPSE_TOGGLE_CENTER, fx.src_toggle, &[]);
    sync_node_box_for_collapse_state(&mut fx.app, fx.src_root);
    release_left_click(&mut fx.app, COLLAPSE_TOGGLE_CENTER, fx.src_toggle, &[]);

    assert!(fx.app.world().get::<NodeCollapsed>(fx.src_root).is_none());
    assert_eq!(
        fx.app.world().resource::<InteractionState>().mode,
        InteractionMode::Idle,
        "Re-expanding via CollapseToggle without HoverMap must never pick up a cable"
    );
    assert_eq!(
        fx.app.world().resource::<AudioGraph>().wires.len(),
        2,
        "No cables should detach when toggling CollapseToggle without HoverMap"
    );
}

#[test]
fn dragging_collapsed_node_header_near_cable_anchors_drags_node_not_cable() {
    let mut fx = build_fixture(false);

    // Collapse the node and update its PortVisualMap anchors to the collapsed header edges.
    press_left_click(
        &mut fx.app,
        COLLAPSE_TOGGLE_CENTER,
        fx.src_toggle,
        &[
            (fx.src_toggle, 0.0),
            (fx.src_header, 1.0),
            (fx.src_root, 2.0),
        ],
    );
    sync_node_box_for_collapse_state(&mut fx.app, fx.src_root);
    release_left_click(
        &mut fx.app,
        COLLAPSE_TOGGLE_CENTER,
        fx.src_toggle,
        &[
            (fx.src_toggle, 0.0),
            (fx.src_header, 1.0),
            (fx.src_root, 2.0),
        ],
    );
    *fx.app
        .world_mut()
        .get_mut::<Interaction>(fx.src_toggle)
        .unwrap() = Interaction::None;

    // Click right on the left header edge (directly over the collapsed input port anchor at x+6, y+14).
    let left_header_edge = Vec2::new(NODE_TOP_LEFT.x + 10.0, NODE_TOP_LEFT.y + 14.0);
    press_left_click(
        &mut fx.app,
        left_header_edge,
        fx.src_header,
        &[(fx.src_header, 0.0), (fx.src_root, 1.0)],
    );

    assert_eq!(
        fx.app.world().resource::<InteractionState>().mode,
        InteractionMode::DraggingNode(fx.src_root),
        "Clicking left header edge of a collapsed node must drag the node, not detach its hidden input cable"
    );
    assert_eq!(
        fx.app.world().resource::<AudioGraph>().wires.len(),
        2,
        "Hidden input/output cables must remain attached when dragging a collapsed node"
    );
}

#[test]
fn wire_drag_hover_does_not_snap_to_hidden_ports_of_collapsed_node() {
    let mut fx = build_fixture(false);

    // Collapse the node so its input port sits at the collapsed header left edge in PortVisualMap.
    press_left_click(
        &mut fx.app,
        COLLAPSE_TOGGLE_CENTER,
        fx.src_toggle,
        &[
            (fx.src_toggle, 0.0),
            (fx.src_header, 1.0),
            (fx.src_root, 2.0),
        ],
    );
    sync_node_box_for_collapse_state(&mut fx.app, fx.src_root);
    release_left_click(
        &mut fx.app,
        COLLAPSE_TOGGLE_CENTER,
        fx.src_toggle,
        &[
            (fx.src_toggle, 0.0),
            (fx.src_header, 1.0),
            (fx.src_root, 2.0),
        ],
    );

    // Start dragging a wire from another node and move cursor right over the collapsed header edge.
    let other_node = NodeId::new();
    let other_port = fx
        .app
        .world_mut()
        .spawn((
            Port {
                node_id: other_node,
                pin_id: "out".to_string(),
                data_type: DataType::Audio,
                is_input: false,
            },
            Interaction::None,
            GlobalTransform::default(),
            UiGlobalTransform::default(),
        ))
        .id();
    let collapsed_in_anchor = Vec2::new(NODE_TOP_LEFT.x + 6.0, NODE_TOP_LEFT.y + 14.0);
    set_cursor(&mut fx.app, collapsed_in_anchor);
    {
        let mut state = fx.app.world_mut().resource_mut::<InteractionState>();
        state.mode = InteractionMode::DraggingWire {
            source_node: other_node,
            source_pin: "out".to_string(),
            source_entity: other_port,
        };
    }
    fx.app
        .world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    fx.app.update();

    assert!(
        fx.app
            .world()
            .resource::<InteractionState>()
            .hovered_port
            .is_none(),
        "Dragging a wire over a collapsed node must NOT snap to its hidden ports"
    );
}

#[test]
fn expanded_node_proximity_snap_on_card_margin_still_picks_up_cable() {
    let mut fx = build_fixture(false);

    // Click 10px away from the visible expanded output port on the NodeViewport card background
    // (simulating forgiving tap/click next to a PortCircle or 3D cable plug cap).
    let near_out_port = EXPANDED_OUT_PORT_POS + Vec2::new(10.0, 0.0);
    press_left_click(
        &mut fx.app,
        near_out_port,
        fx.src_root,
        &[(fx.src_root, 0.0)],
    );

    assert!(
        matches!(
            fx.app.world().resource::<InteractionState>().mode,
            InteractionMode::DraggingWire { .. }
        ),
        "Forgiving proximity click near a visible expanded port must still pick up its cable"
    );
}

#[test]
fn clicking_ui_button_within_snap_radius_of_port_does_not_pick_up_cable() {
    let mut fx = build_fixture(false);

    // Spawn a vut::Button inside the node body only 8px away from the expanded output port.
    let btn_entity = fx
        .app
        .world_mut()
        .spawn((
            vut::Button,
            Node::default(),
            Visibility::Visible,
            Interaction::None,
            ChildOf(fx.src_body),
        ))
        .id();

    let btn_pos = EXPANDED_OUT_PORT_POS + Vec2::new(-8.0, 0.0);
    press_left_click(
        &mut fx.app,
        btn_pos,
        btn_entity,
        &[(btn_entity, 0.0), (fx.src_root, 1.0)],
    );

    assert_eq!(
        fx.app.world().resource::<InteractionState>().mode,
        InteractionMode::Idle,
        "Clicking a vut::Button near a port must not steal the click to pick up a cable"
    );
    assert_eq!(
        fx.app.world().resource::<AudioGraph>().wires.len(),
        2,
        "Connected cables must stay intact when clicking a nearby UI button"
    );
}

#[test]
fn minimize_at_overview_zoom_near_expanded_output_port_does_not_pick_up_cable() {
    let mut fx = build_fixture(false);
    // At overview zoom (0.55x), the expanded output port sits within ~16px of CollapseToggle (-).
    let close_expanded_out = COLLAPSE_TOGGLE_CENTER + Vec2::new(6.0, 14.0);
    set_port_layout_pos(&mut fx.app, fx.src_out_port, close_expanded_out);
    fx.app
        .world_mut()
        .resource_mut::<InteractionState>()
        .zoom_level = 0.55;
    fx.app.update();

    press_left_click(
        &mut fx.app,
        COLLAPSE_TOGGLE_CENTER,
        fx.src_toggle,
        &[
            (fx.src_toggle, 0.0),
            (fx.src_header, 1.0),
            (fx.src_root, 2.0),
        ],
    );
    release_left_click(
        &mut fx.app,
        COLLAPSE_TOGGLE_CENTER,
        fx.src_toggle,
        &[
            (fx.src_toggle, 0.0),
            (fx.src_header, 1.0),
            (fx.src_root, 2.0),
        ],
    );

    assert!(
        fx.app.world().get::<NodeCollapsed>(fx.src_root).is_some(),
        "Node must collapse at overview zoom"
    );
    assert_eq!(
        fx.app.world().resource::<InteractionState>().mode,
        InteractionMode::Idle,
        "Minimizing at overview zoom must not pick up an adjacent expanded output port"
    );
    assert_eq!(
        fx.app.world().resource::<AudioGraph>().wires.len(),
        2,
        "All wires must remain attached when minimizing at overview zoom"
    );
}

#[test]
fn clicking_expanded_node_header_near_port_drags_node_not_cable() {
    let mut fx = build_fixture(false);
    // Place expanded output port close to the header bottom edge (within 24px snap radius).
    let header_click = Vec2::new(NODE_TOP_LEFT.x + NODE_W - 44.0, NODE_TOP_LEFT.y + 24.0);
    set_port_layout_pos(
        &mut fx.app,
        fx.src_out_port,
        header_click + Vec2::new(8.0, 10.0),
    );
    fx.app.update();

    press_left_click(
        &mut fx.app,
        header_click,
        fx.src_header,
        &[(fx.src_header, 0.0), (fx.src_root, 1.0)],
    );

    assert_eq!(
        fx.app.world().resource::<InteractionState>().mode,
        InteractionMode::DraggingNode(fx.src_root),
        "Clicking NodeHeader near an expanded port must drag the node rather than stealing a cable"
    );
    assert_eq!(
        fx.app.world().resource::<AudioGraph>().wires.len(),
        2,
        "Wires must stay intact when grabbing NodeHeader"
    );
}
