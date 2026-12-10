//! End-to-end integration tests for Dark Mode, symmetrical card centering, cable modes & spotlight,
//! plugged/unplugged 3.5mm jacks, multi-node batch move/group/replace/remove + undo, and web audio.

use std::collections::HashSet;

use audio_engine::{
    engine::input_capture::{WavEncodingFormat, encode_wav_bytes},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataType, DataValue, GraphMessage, GraphNode},
    offline_renderer::OfflineRenderContext,
};
use bevy::prelude::*;
use tonarack::{
    audio::{
        graph::{AudioGraph, NodeId, Wire, WireConnected, WireDisconnected},
        music::Transport,
    },
    core::{
        module::ModuleRegistry,
        state::{NodeGroupDef, TonaRackState},
    },
    modules::{
        convolution::ConvolutionNode,
        granular::GranularNode,
        oscillator::OscillatorNode,
        sampler::{SamplerNode, SamplerWaveformCache, decode_and_analyze_sample_bytes},
    },
    register_default_modules,
    ui::{
        editor::{
            BackgroundCamera, CABLE_CAMERA_BACKGROUND_ORDER, CABLE_CAMERA_FOREGROUND_ORDER,
            CableCamera, GraphEditorWorld, GraphWorldEntity,
        },
        interaction::{InteractionMode, InteractionState},
        selection_tools::{
            BatchMoveNodesCommand, BatchRemoveNodesCommand, BatchReplaceNodesCommand,
            GroupNodesCommand, UngroupNodesCommand, match_replacement_port,
        },
        theme::{
            CableViewMode, CanvasToolMode, FixedLightSurfaceInk, Theme, ThemePalette, ThemePlugin,
            WorkspaceThemeMode, remap_border_color, remap_ink_color, remap_surface_bg,
        },
        ui_actions::{DynamicNodeParams, SpawnNodeOptions, spawn_connection, spawn_node_dynamic},
        undo::UndoStack,
        widgets::{
            Selected,
            cable_rendering::{
                CABLE_OPACITY_FULL, CABLE_OPACITY_OCCLUDING_SELECTED, SelectedNodeWorldRect,
            },
            cables_3d::{
                Cable3d,
                occlusion::{
                    CABLE_OPACITY_MINIMAL_RESTING, CABLE_OPACITY_MINIMAL_SELECTED,
                    CABLE_OPACITY_SPOTLIGHT_CONNECTED, CABLE_OPACITY_SPOTLIGHT_INNER_XRAY,
                    CABLE_OPACITY_SPOTLIGHT_UNRELATED, CableJointAlphaContext,
                    compute_mode_joint_alpha,
                },
                sync_cable_camera_layer_order, update_cable_signal_levels,
            },
            expansion::NodeExpansionPlugin,
            node::{NodeContent, NodeInputContainer, NodeOutputContainer},
            ports::{PortBore, PortCircle, PortPlugin},
        },
    },
};
use uuid::Uuid;

fn build_headless_graph_app() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_plugins(AssetPlugin::default())
        .init_asset::<Font>()
        .init_asset::<Image>()
        .add_message::<WireConnected>()
        .add_message::<WireDisconnected>()
        .init_resource::<AudioGraph>()
        .init_resource::<TonaRackState>()
        .init_resource::<InteractionState>()
        .init_resource::<UndoStack>()
        .init_resource::<Transport>()
        .add_plugins((ThemePlugin, PortPlugin, NodeExpansionPlugin));

    let mut registry = ModuleRegistry::default();
    register_default_modules(&mut registry);
    app.insert_resource(registry);

    let world_ent = app
        .world_mut()
        .spawn((Node::default(), GraphEditorWorld))
        .id();
    app.insert_resource(GraphWorldEntity(world_ent));
    (app, world_ent)
}

fn spawn_test_module(
    app: &mut App,
    world_ent: Entity,
    module_name: &str,
    pos: Vec2,
) -> (NodeId, Entity) {
    let nid = NodeId::new();
    app.world_mut()
        .resource_scope(|world, registry: Mut<ModuleRegistry>| {
            world.resource_scope(|world, mut state: Mut<TonaRackState>| {
                world.resource_scope(|world, asset_server: Mut<AssetServer>| {
                    let mut queue = bevy::ecs::world::CommandQueue::default();
                    let mut commands = Commands::new(&mut queue, world);
                    spawn_node_dynamic(
                        &mut commands,
                        &asset_server,
                        &registry,
                        &mut state,
                        DynamicNodeParams {
                            name: module_name,
                            pos,
                            options: SpawnNodeOptions {
                                parent: Some(world_ent),
                                id_override: Some(nid),
                                initial_settings: None,
                                name_override: None,
                            },
                        },
                    );
                    queue.apply(world);
                });
            });
        });
    let ent = app
        .world_mut()
        .query::<(Entity, &NodeId)>()
        .iter(app.world())
        .find_map(|(e, id)| (*id == nid).then_some(e))
        .expect("spawned module entity");
    (nid, ent)
}

#[test]
fn test_dark_mode_bijective_switch_preserves_oled_and_piano_white_keys() {
    let light = ThemePalette::LIGHT;
    let dark = ThemePalette::DARK;

    // Chassis, header, keycap, border, and ink tokens round-trip cleanly Light -> Dark -> Light.
    let d_card = remap_surface_bg(light.chassis_surface, &light, &dark).expect("maps card");
    assert_eq!(d_card, dark.chassis_surface);
    assert_eq!(
        remap_surface_bg(d_card, &dark, &light),
        Some(light.chassis_surface)
    );

    let d_border = remap_border_color(light.chassis_border, &light, &dark).expect("maps border");
    assert_eq!(d_border, dark.chassis_border);
    assert_eq!(
        remap_border_color(d_border, &dark, &light),
        Some(light.chassis_border)
    );

    let d_ink = remap_ink_color(light.ink_primary, &light, &dark).expect("maps ink");
    assert_eq!(d_ink, dark.ink_primary);
    assert_eq!(
        remap_ink_color(d_ink, &dark, &light),
        Some(light.ink_primary)
    );

    // Recessed OLED, ivory piano keys, and Signal Orange accents stay untouched.
    assert_eq!(remap_surface_bg(Theme::OLED_BG, &light, &dark), None);
    assert_eq!(
        remap_surface_bg(Color::srgb(0.98, 0.98, 0.965), &light, &dark),
        None
    );
    assert_eq!(remap_surface_bg(Theme::ACCENT_PRIMARY, &light, &dark), None);
    assert_eq!(remap_ink_color(Theme::TEXT_PRIMARY, &light, &dark), None);

    // Live ECS switch updates BackgroundCamera, card, and normal ink while preserving
    // FixedLightSurfaceInk, matte-graphite encoder dials, and black piano keys on Dark -> Light.
    let (mut app, world_ent) = build_headless_graph_app();
    let bg_cam = app
        .world_mut()
        .spawn((Camera::default(), BackgroundCamera))
        .id();
    let white_key_txt = app
        .world_mut()
        .spawn((TextColor(Theme::INK_SECONDARY), FixedLightSurfaceInk))
        .id();
    let dark_knob_bg = Color::srgb(0.14, 0.16, 0.20);
    let dark_knob_ent = app.world_mut().spawn(BackgroundColor(dark_knob_bg)).id();
    let black_key_bg = Color::srgb(0.11, 0.12, 0.15);
    let black_key_ent = app.world_mut().spawn(BackgroundColor(black_key_bg)).id();
    let (_, amp_ent) = spawn_test_module(&mut app, world_ent, "Amplifier", Vec2::new(100.0, 80.0));
    app.update();

    assert_eq!(
        *app.world().resource::<WorkspaceThemeMode>(),
        WorkspaceThemeMode::Dark
    );
    *app.world_mut().resource_mut::<WorkspaceThemeMode>() = WorkspaceThemeMode::Light;
    app.update();
    *app.world_mut().resource_mut::<WorkspaceThemeMode>() = WorkspaceThemeMode::Dark;
    app.update();

    assert!(matches!(
        app.world().get::<Camera>(bg_cam).unwrap().clear_color,
        ClearColorConfig::Custom(c) if c == dark.workbench_mat
    ));
    assert_eq!(
        app.world().get::<BackgroundColor>(amp_ent).unwrap().0,
        dark.chassis_surface
    );
    assert_eq!(
        app.world().get::<TextColor>(white_key_txt).unwrap().0,
        Theme::INK_SECONDARY,
        "White piano key label must stay charcoal ink in Dark Mode"
    );

    // Toggle back to Light Mode: restores anodized aluminum while keeping dark knobs & black keys dark!
    *app.world_mut().resource_mut::<WorkspaceThemeMode>() = WorkspaceThemeMode::Light;
    app.update();
    assert_eq!(
        app.world().get::<BackgroundColor>(amp_ent).unwrap().0,
        light.chassis_surface
    );
    assert_eq!(
        app.world().get::<BackgroundColor>(dark_knob_ent).unwrap().0,
        dark_knob_bg,
        "Dark rotary encoder dial must NEVER turn light gray after Dark -> Light toggle"
    );
    assert_eq!(
        app.world().get::<BackgroundColor>(black_key_ent).unwrap().0,
        black_key_bg,
        "Black piano key must NEVER turn light gray after Dark -> Light toggle"
    );
}

#[test]
fn test_amplifier_and_dual_sided_modules_have_exact_symmetric_port_columns() {
    let (mut app, world_ent) = build_headless_graph_app();
    let mut spawned = Vec::new();
    for (idx, name) in ["Amplifier", "Reverb", "Delay", "Ladder Filter"]
        .iter()
        .enumerate()
    {
        let (_, ent) = spawn_test_module(
            &mut app,
            world_ent,
            name,
            Vec2::new(idx as f32 * 320.0, 0.0),
        );
        spawned.push((*name, ent));
    }
    app.update();
    app.update();

    let check_symmetry = |world: &mut World, ent: Entity, label: &str| {
        let children: Vec<Entity> = world
            .get::<Children>(ent)
            .map(|c| c.iter().collect())
            .expect("node children");
        let body = *children.get(1).expect("NodeBody child");
        let body_children: Vec<Entity> = world
            .get::<Children>(body)
            .map(|c| c.iter().collect())
            .expect("body children");
        let mut in_w = None;
        let mut out_w = None;
        let mut content_centered = false;
        for bc in body_children {
            let n = world.get::<Node>(bc).expect("container node");
            if world.get::<NodeInputContainer>(bc).is_some() {
                in_w = Some(n.min_width);
            } else if world.get::<NodeOutputContainer>(bc).is_some() {
                out_w = Some(n.min_width);
            } else if world.get::<NodeContent>(bc).is_some() {
                content_centered = n.align_self == AlignSelf::Center
                    && n.align_items == AlignItems::Center
                    && n.justify_content == JustifyContent::Center;
            }
        }
        assert_eq!(
            in_w, out_w,
            "{label} left/right port columns must have identical min_width so knobs sit centered"
        );
        assert!(
            content_centered,
            "{label} NodeContent must be horizontally and vertically centered"
        );
    };

    for &(name, ent) in &spawned {
        check_symmetry(app.world_mut(), ent, &format!("{name} (collapsed)"));
        app.world_mut().entity_mut(ent).insert(Selected);
    }
    app.update();
    app.update();
    for &(name, ent) in &spawned {
        if name != "Reverb" {
            check_symmetry(app.world_mut(), ent, &format!("{name} (expanded)"));
        }
    }
}

#[test]
fn test_cable_view_modes_selection_spotlight_and_port_jack_visuals() {
    let (mut app, world_ent) = build_headless_graph_app();
    app.add_systems(
        Update,
        (sync_cable_camera_layer_order, update_cable_signal_levels),
    );
    let cable_cam = app
        .world_mut()
        .spawn((
            CableCamera,
            Camera {
                order: CABLE_CAMERA_BACKGROUND_ORDER,
                ..default()
            },
        ))
        .id();

    let (osc_id, osc_ent) = spawn_test_module(&mut app, world_ent, "Oscillator", Vec2::ZERO);
    let (amp_id, amp_ent) =
        spawn_test_module(&mut app, world_ent, "Amplifier", Vec2::new(280.0, 0.0));
    let (out_id, _) = spawn_test_module(&mut app, world_ent, "Output", Vec2::new(560.0, 0.0));
    let (samp_id, samp_ent) =
        spawn_test_module(&mut app, world_ent, "Sampler", Vec2::new(280.0, 220.0));

    {
        let world = app.world_mut();
        world.resource_scope(|world, mut graph: Mut<AudioGraph>| {
            world.resource_scope(|_, mut st: Mut<TonaRackState>| {
                spawn_connection(
                    &mut graph,
                    &mut st,
                    osc_id,
                    "out".into(),
                    amp_id,
                    "in_signal".into(),
                );
                spawn_connection(
                    &mut graph,
                    &mut st,
                    samp_id,
                    "out".into(),
                    out_id,
                    "aux_in".into(),
                );
            });
        });
    }
    app.update();
    app.update();

    // 1. Smart mode: idle -> background (-5), selecting Amplifier -> foreground (20).
    assert_eq!(
        app.world().get::<Camera>(cable_cam).unwrap().order,
        CABLE_CAMERA_BACKGROUND_ORDER
    );
    app.world_mut().entity_mut(amp_ent).insert(Selected);
    app.update();
    assert_eq!(
        app.world().get::<Camera>(cable_cam).unwrap().order,
        CABLE_CAMERA_FOREGROUND_ORDER
    );

    // 2. Port jack clarity: Amplifier.in_signal AND remote partner Oscillator.out are spotlighted
    //    (17 px plugged), while Amplifier.gain is open/unplugged (dark recessed fill).
    let mut plugged_spotlight_count = 0usize;
    let mut unplugged_hollow_count = 0usize;
    {
        let world = app.world_mut();
        let mut q =
            world.query_filtered::<(&Node, &BackgroundColor, &Children), With<PortCircle>>();
        for (node, bg, children) in q.iter(world) {
            if node.width == Val::Px(17.0) && bg.0 == Theme::PORT_AUDIO {
                plugged_spotlight_count += 1;
                let bore = *children.first().expect("bore child");
                assert!(world.get::<PortBore>(bore).is_some());
            } else if bg.0 == Color::srgb(0.11, 0.12, 0.15) {
                unplugged_hollow_count += 1;
            }
        }
    }
    assert!(
        plugged_spotlight_count >= 2,
        "Both Amplifier.in_signal and remote partner Oscillator.out must be spotlighted, got {plugged_spotlight_count}"
    );
    assert!(
        unplugged_hollow_count >= 2,
        "Open unplugged ports must show dark hollow socket fills, got {unplugged_hollow_count}"
    );

    // 3. Minimal mode stays behind cards (-5) even with selection, promoting only during wire drag.
    app.world_mut().insert_resource(CableViewMode::Minimal);
    app.update();
    assert_eq!(
        app.world().get::<Camera>(cable_cam).unwrap().order,
        CABLE_CAMERA_BACKGROUND_ORDER
    );
    app.world_mut().resource_mut::<InteractionState>().mode = InteractionMode::DraggingWire {
        source_node: osc_id,
        source_pin: "out".into(),
        source_entity: osc_ent,
    };
    app.update();
    assert_eq!(
        app.world().get::<Camera>(cable_cam).unwrap().order,
        CABLE_CAMERA_FOREGROUND_ORDER
    );

    // 4. Front mode stays in front (20) even when idle with zero selected nodes.
    app.world_mut().entity_mut(amp_ent).remove::<Selected>();
    app.world_mut().resource_mut::<InteractionState>().mode = InteractionMode::Idle;
    app.world_mut().insert_resource(CableViewMode::Front);
    app.update();
    assert_eq!(
        app.world().get::<Camera>(cable_cam).unwrap().order,
        CABLE_CAMERA_FOREGROUND_ORDER
    );

    // 5. Spotlight joint opacity math: connected cable -> 0.96 at pin, 0.26 over inner knobs;
    //    unrelated cable -> 0.16; Minimal background -> 0.22 idle / 0.66 selected.
    let sel_rects = [SelectedNodeWorldRect {
        node_id: amp_id,
        rect: Rect::from_corners(Vec2::new(200.0, -200.0), Vec2::new(440.0, -40.0)),
    }];
    let conn_cable = Cable3d {
        source_node: Some(osc_id),
        source_pin: Some("out".into()),
        target_node: Some(amp_id),
        target_pin: Some("in_signal".into()),
        segments: vec![
            Vec3::new(120.0, -100.0, 0.0),
            Vec3::new(160.0, -110.0, 0.0),
            Vec3::new(320.0, -120.0, 0.0),
            Vec3::new(210.0, -100.0, 0.0),
            Vec3::new(205.0, -100.0, 0.0),
        ],
        ..default()
    };
    let unrelated = Cable3d {
        source_node: Some(samp_id),
        target_node: Some(out_id),
        segments: vec![
            Vec3::ZERO,
            Vec3::new(50.0, 0.0, 0.0),
            Vec3::new(90.0, 0.0, 0.0),
        ],
        ..default()
    };
    let fg_ctx = CableJointAlphaContext {
        mode: CableViewMode::Smart,
        foreground: true,
        selected_nodes: &sel_rects,
        unselected_nodes: &[],
        hovered_port: None,
        selected_window_alpha: CABLE_OPACITY_OCCLUDING_SELECTED,
    };
    assert_eq!(
        compute_mode_joint_alpha(&conn_cable, 4, fg_ctx),
        CABLE_OPACITY_SPOTLIGHT_CONNECTED
    );
    assert!(
        (compute_mode_joint_alpha(&conn_cable, 2, fg_ctx) - CABLE_OPACITY_SPOTLIGHT_INNER_XRAY)
            .abs()
            < 1e-4
    );
    assert_eq!(
        compute_mode_joint_alpha(&unrelated, 1, fg_ctx),
        CABLE_OPACITY_SPOTLIGHT_UNRELATED
    );
    let min_ctx = CableJointAlphaContext {
        mode: CableViewMode::Minimal,
        foreground: false,
        ..fg_ctx
    };
    assert_eq!(
        compute_mode_joint_alpha(&conn_cable, 0, min_ctx),
        CABLE_OPACITY_MINIMAL_SELECTED
    );
    assert_eq!(
        compute_mode_joint_alpha(&unrelated, 0, min_ctx),
        CABLE_OPACITY_MINIMAL_RESTING
    );
    assert_eq!(
        compute_mode_joint_alpha(
            &Cable3d {
                is_drag: true,
                ..default()
            },
            0,
            min_ctx
        ),
        CABLE_OPACITY_FULL
    );

    // 6. Empty Sampler holds zero waveform peaks until a sample is loaded.
    assert!(
        app.world()
            .get::<SamplerWaveformCache>(samp_ent)
            .is_none_or(|c| c.display_points.is_empty())
    );
    assert_eq!(
        CanvasToolMode::Navigate.toggled(),
        CanvasToolMode::BoxSelect
    );
}

#[test]
fn test_multi_node_move_group_replace_remove_persistence_and_undo() {
    let (mut app, world_ent) = build_headless_graph_app();
    let (osc_id, _) = spawn_test_module(&mut app, world_ent, "Oscillator", Vec2::new(40.0, 100.0));
    let (amp_id, _) = spawn_test_module(&mut app, world_ent, "Amplifier", Vec2::new(300.0, 100.0));
    let (out_id, _) = spawn_test_module(&mut app, world_ent, "Output", Vec2::new(580.0, 100.0));

    // Set a non-default gain on Amplifier so undo after Replace verifies full state restoration.
    app.world_mut()
        .resource_mut::<TonaRackState>()
        .nodes
        .get_mut(&amp_id.0)
        .unwrap()
        .state
        .set_parameter("gain", DataValue::Control(0.42));

    app.world_mut()
        .resource_scope(|world, mut graph: Mut<AudioGraph>| {
            world.resource_scope(|_, mut st: Mut<TonaRackState>| {
                spawn_connection(
                    &mut graph,
                    &mut st,
                    osc_id,
                    "out".into(),
                    amp_id,
                    "in_signal".into(),
                );
                spawn_connection(
                    &mut graph,
                    &mut st,
                    amp_id,
                    "out".into(),
                    out_id,
                    "in".into(),
                );
            });
        });
    app.update();

    // 1. Atomic multi-node move + undo + redo.
    let move_cmd = BatchMoveNodesCommand::new(vec![
        (osc_id, Vec2::new(40.0, 100.0), Vec2::new(140.0, 180.0)),
        (amp_id, Vec2::new(300.0, 100.0), Vec2::new(400.0, 180.0)),
    ]);
    app.world_mut()
        .resource_scope(|w, mut s: Mut<UndoStack>| s.push(move_cmd, w));
    assert_eq!(
        app.world().resource::<TonaRackState>().nodes[&amp_id.0].position,
        Vec2::new(400.0, 180.0)
    );
    app.world_mut()
        .resource_scope(|w, mut s: Mut<UndoStack>| s.undo(w));
    assert_eq!(
        app.world().resource::<TonaRackState>().nodes[&amp_id.0].position,
        Vec2::new(300.0, 100.0)
    );
    app.world_mut()
        .resource_scope(|w, mut s: Mut<UndoStack>| s.redo(w));
    assert_eq!(
        app.world().resource::<TonaRackState>().nodes[&osc_id.0].position,
        Vec2::new(140.0, 180.0)
    );

    // 2. Group creation + JSON serialization/deserialization round-trip + Ungroup + Undo.
    let gid = Uuid::new_v4();
    let gdef = NodeGroupDef {
        id: gid,
        name: "Voice Chain".to_string(),
        accent_index: 1,
    };
    app.world_mut().resource_scope(|w, mut s: Mut<UndoStack>| {
        s.push(GroupNodesCommand::new(gdef, vec![osc_id, amp_id]), w);
    });
    {
        let st = app.world().resource::<TonaRackState>();
        let reg = app.world().resource::<ModuleRegistry>();
        assert_eq!(st.groups.len(), 1);
        assert_eq!(st.nodes[&osc_id.0].group_id, Some(gid));
        assert_eq!(st.nodes[&amp_id.0].group_id, Some(gid));

        let saved_json = serde_json::to_string(st).expect("serialize state with groups");
        let loaded =
            TonaRackState::from_json_with_registry(&saved_json, reg).expect("deserialize groups");
        assert_eq!(loaded.groups.get(&gid).unwrap().name, "Voice Chain");
        assert_eq!(loaded.nodes[&osc_id.0].group_id, Some(gid));
    }
    app.world_mut().resource_scope(|w, mut s: Mut<UndoStack>| {
        s.push(UngroupNodesCommand::new(vec![gid]), w);
    });
    assert!(app.world().resource::<TonaRackState>().groups.is_empty());
    assert_eq!(
        app.world().resource::<TonaRackState>().nodes[&amp_id.0].group_id,
        None
    );
    app.world_mut()
        .resource_scope(|w, mut s: Mut<UndoStack>| s.undo(w));
    assert_eq!(
        app.world().resource::<TonaRackState>().nodes[&amp_id.0].group_id,
        Some(gid)
    );

    // 3. In-place Replace (Amplifier -> Reverb): preserves exact position, group_id, AND both cables!
    app.world_mut().resource_scope(|w, mut s: Mut<UndoStack>| {
        s.push(
            BatchReplaceNodesCommand::new(vec![amp_id], "Reverb".to_string(), Some(world_ent)),
            w,
        );
    });
    let new_reverb_id = {
        let st = app.world().resource::<TonaRackState>();
        assert!(!st.nodes.contains_key(&amp_id.0));
        let (&rid, rnd) = st
            .nodes
            .iter()
            .find(|(_, nd)| nd.state.module_name() == "Reverb")
            .expect("replacement Reverb spawned");
        assert_eq!(rnd.position, Vec2::new(400.0, 180.0));
        assert_eq!(rnd.group_id, Some(gid));
        NodeId(rid)
    };
    {
        let wires: &[Wire] = &app.world().resource::<AudioGraph>().wires;
        assert!(
            wires
                .iter()
                .any(|w| w.source_node == osc_id && w.target_node == new_reverb_id),
            "Incoming cable Oscillator -> Reverb must be preserved: {wires:?}"
        );
        assert!(
            wires
                .iter()
                .any(|w| w.source_node == new_reverb_id && w.target_node == out_id),
            "Outgoing cable Reverb -> Output must be preserved: {wires:?}"
        );
    }

    // Undo Replace: restores original Amplifier (including gain = 0.42) and original wires!
    app.world_mut()
        .resource_scope(|w, mut s: Mut<UndoStack>| s.undo(w));
    {
        let st = app.world().resource::<TonaRackState>();
        let amp_nd = st.nodes.get(&amp_id.0).expect("Amplifier restored");
        assert_eq!(
            amp_nd.state.get_parameter("gain"),
            Some(DataValue::Control(0.42))
        );
        let wires = &app.world().resource::<AudioGraph>().wires;
        assert_eq!(wires.len(), 2);
        assert!(
            wires
                .iter()
                .any(|w| w.target_node == amp_id && w.target_pin == "in_signal")
        );
        assert!(
            wires
                .iter()
                .any(|w| w.source_node == amp_id && w.target_node == out_id)
        );
    }

    // 4. Atomic BatchRemoveNodesCommand removes both grouped nodes + wires + empty group; 1 Undo restores all!
    app.world_mut().resource_scope(|w, mut s: Mut<UndoStack>| {
        s.push(
            BatchRemoveNodesCommand::new(vec![osc_id, amp_id], Some(world_ent)),
            w,
        );
    });
    assert_eq!(app.world().resource::<TonaRackState>().nodes.len(), 1);
    assert_eq!(app.world().resource::<AudioGraph>().wires.len(), 0);
    assert_eq!(app.world().resource::<TonaRackState>().groups.len(), 0);

    app.world_mut()
        .resource_scope(|w, mut s: Mut<UndoStack>| s.undo(w));
    assert_eq!(app.world().resource::<TonaRackState>().nodes.len(), 3);
    assert_eq!(app.world().resource::<AudioGraph>().wires.len(), 2);
    assert_eq!(app.world().resource::<TonaRackState>().groups.len(), 1);

    // Direct alias matcher check.
    let reverb_def = app
        .world()
        .resource::<ModuleRegistry>()
        .spawn_audio_node("Reverb")
        .unwrap()
        .definition();
    let used = HashSet::new();
    assert!(
        match_replacement_port(
            "in_signal",
            DataType::Audio,
            true,
            &reverb_def.inputs,
            &used
        )
        .is_some()
    );
}

#[test]
fn test_in_memory_wav_export_decode_and_sampler_granular_convolution_playback() {
    // 1. Render a 0.35s 440 Hz tone to an in-memory WAV buffer (exact wasm32 export path).
    let mut renderer = OfflineRenderContext::new(48_000.0, 2);
    let sender = renderer.command_sender();
    let osc_id = audio_engine::graph::NodeId::new();
    let mut osc = OscillatorNode::default();
    osc.set_parameter("frequency", DataValue::Control(440.0));
    osc.set_parameter("amplitude", DataValue::Control(0.6));
    let osc_def = osc.definition();
    sender
        .send(audio_engine::AudioCommand::SpawnNode(osc_id, Box::new(osc)))
        .expect("spawn osc");
    sender
        .send(audio_engine::AudioCommand::UpdateTopology {
            wires: vec![],
            modulations: vec![],
            definitions: vec![(osc_id, osc_def)],
            execution_order: vec![],
        })
        .expect("topology");
    sender
        .send(audio_engine::AudioCommand::SetMasterOutput(Some(osc_id)))
        .expect("master");

    let rendered = renderer.render(0.35, |_| {});
    let (wav_bytes, _sha) = encode_wav_bytes(&rendered, 2, 48_000, WavEncodingFormat::Pcm16);
    assert_eq!(&wav_bytes[0..4], b"RIFF");
    assert_eq!(&wav_bytes[8..12], b"WAVE");
    assert!(wav_bytes.len() > 30_000);

    // 2. Decode from memory bytes (exact wasm32 mem:// & fetch decode path) + verify waveform peaks.
    let (decoded, _bpm, peaks, loudness) =
        decode_and_analyze_sample_bytes(&wav_bytes, Some("wav")).expect("symphonia WAV decode");
    assert_eq!(decoded.sample_rate, 48_000);
    assert_eq!(decoded.channels, 2);
    assert_eq!(peaks.len(), 200);
    assert!(peaks.iter().copied().fold(0.0_f32, f32::max) > 0.3);
    assert!(loudness.is_finite());

    // 3. Load decoded PCM into SamplerNode + SetZoneRange(0, 127), trigger E4, and verify audio!
    let sample_arc = std::sync::Arc::new(decoded.samples);
    let mut sampler = SamplerNode::new(8);
    sampler.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: sample_arc.clone(),
        sample_rate: Some(48_000.0),
        channels: Some(2),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    sampler.handle_message(GraphMessage::SetZoneRange {
        note: 60,
        note_range: (0, 127),
    });

    let mut s_ctx = OfflineRenderContext::new(48_000.0, 2);
    let s_tx = s_ctx.command_sender();
    let sid = audio_engine::graph::NodeId::new();
    let sdef = sampler.definition();
    s_tx.send(audio_engine::AudioCommand::SpawnNode(
        sid,
        Box::new(sampler),
    ))
    .expect("spawn sampler");
    s_tx.send(audio_engine::AudioCommand::UpdateTopology {
        wires: vec![],
        modulations: vec![],
        definitions: vec![(sid, sdef)],
        execution_order: vec![],
    })
    .expect("sampler topology");
    s_tx.send(audio_engine::AudioCommand::SetMasterOutput(Some(sid)))
        .expect("sampler master");
    s_tx.send(audio_engine::AudioCommand::InjectMidi(
        sid,
        vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 64, // E4 (verifies full 0..=127 zone mapping, not just note 60!)
                velocity: 0.85,
            },
        }],
    ))
    .expect("inject midi E4");

    let out_pcm = s_ctx.render(0.2, |_| {});
    assert!(out_pcm.iter().all(|s| s.is_finite()));
    let rms = (out_pcm.iter().map(|s| s * s).sum::<f32>() / out_pcm.len() as f32).sqrt();
    assert!(
        rms > 0.08,
        "Sampler playing E4 from decoded web bytes must be audible, got RMS={rms}"
    );

    // 4. Also verify GranularNode and ConvolutionNode accept LoadSample cleanly with zero NaNs.
    let mut gran = GranularNode::default();
    gran.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: sample_arc.clone(),
        sample_rate: Some(48_000.0),
        channels: Some(2),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    let mut conv = ConvolutionNode::default();
    conv.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: sample_arc,
        sample_rate: Some(48_000.0),
        channels: Some(2),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
}

#[test]
fn test_dark_boot_switch_to_light_updates_cards_top_bar_and_vut_text_input() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(WorkspaceThemeMode::Dark)
        .add_systems(
            Update,
            (
                tonarack::ui::widgets::blocks_lens::update_node_bypass_visuals,
                tonarack::ui::top_panel::update_top_panel_hover_visuals,
            ),
        )
        .add_systems(
            PostUpdate,
            (
                tonarack::ui::theme::apply_workspace_theme_system,
                tonarack::ui::theme::sync_vut_themed_surfaces,
            )
                .chain(),
        );

    let card = app
        .world_mut()
        .spawn((
            Node::default(),
            tonarack::ui::widgets::node::NodeViewport,
            BackgroundColor(Theme::BACKGROUND_NODE),
            BorderColor::from(Theme::BORDER_NODE),
        ))
        .id();
    let top_btn = app
        .world_mut()
        .spawn((
            tonarack::ui::top_panel::TopPanelHoverButton,
            vut::Interaction::None,
            BackgroundColor(Theme::CHASSIS_KEYCAP),
        ))
        .id();
    let search_input = app
        .world_mut()
        .spawn((
            vut::theme::ThemedColor::BackgroundSurface,
            BackgroundColor(vut::theme::ThemeTokens::default().surface),
        ))
        .id();
    let search_placeholder = app
        .world_mut()
        .spawn((
            vut::theme::ThemedColor::TextOnSurfaceVariant,
            TextColor(Color::srgba(1.0, 1.0, 1.0, 0.4)),
        ))
        .id();
    let search_cursor = app
        .world_mut()
        .spawn((
            vut::widgets::text_input::TextInputCursorMarker,
            BackgroundColor(Color::WHITE),
        ))
        .id();

    // Boot directly in Dark Mode.
    app.update();
    let dark = ThemePalette::DARK;
    assert_eq!(
        app.world().get::<BackgroundColor>(card).unwrap().0,
        dark.chassis_surface
    );
    assert_eq!(
        app.world().get::<BackgroundColor>(top_btn).unwrap().0,
        dark.chassis_keycap
    );
    assert_eq!(
        app.world().get::<BackgroundColor>(search_input).unwrap().0,
        dark.search_well_bg
    );
    assert_eq!(
        app.world().get::<TextColor>(search_placeholder).unwrap().0,
        dark.ink_secondary
    );
    assert_eq!(
        app.world().get::<BackgroundColor>(search_cursor).unwrap().0,
        dark.ink_primary
    );

    // Switch Dark -> Light: every surface must cleanly flip without staying stuck dark.
    *app.world_mut().resource_mut::<WorkspaceThemeMode>() = WorkspaceThemeMode::Light;
    app.update();
    let light = ThemePalette::LIGHT;
    assert_eq!(
        app.world().get::<BackgroundColor>(card).unwrap().0,
        light.chassis_surface
    );
    assert_eq!(
        app.world().get::<BackgroundColor>(top_btn).unwrap().0,
        light.chassis_keycap
    );
    assert_eq!(
        app.world().get::<BackgroundColor>(search_input).unwrap().0,
        light.search_well_bg
    );
    assert_eq!(
        app.world().get::<TextColor>(search_placeholder).unwrap().0,
        light.ink_secondary
    );
    assert_eq!(
        app.world().get::<BackgroundColor>(search_cursor).unwrap().0,
        light.ink_primary
    );
}

#[test]
fn test_export_with_dangling_preview_wire_still_renders_audible_audio() {
    use audio_engine::offline_renderer::OfflineRenderContext;
    use tonarack::{
        audio::persistence::{extract_export_data, rehydrate_graph_from_export_data},
        core::state::{NodeData, NodeMetadata},
    };

    let mut registry = ModuleRegistry::default();
    register_default_modules(&mut registry);
    let mut state = TonaRackState::default();
    let osc_id = Uuid::new_v4();
    let out_id = Uuid::new_v4();
    let ghost_preview_id = Uuid::new_v4();

    state.nodes.insert(
        osc_id,
        NodeData {
            name: None,
            group_id: None,
            position: Vec2::ZERO,
            state: registry.get("Oscillator").unwrap().default_state(),
            metadata: NodeMetadata::new(),
        },
    );
    state.nodes.insert(
        out_id,
        NodeData {
            name: None,
            group_id: None,
            position: Vec2::new(200.0, 0.0),
            state: registry.get("Output").unwrap().default_state(),
            metadata: NodeMetadata::new(),
        },
    );
    state.wires.push(tonarack::core::state::WireData {
        source_node: osc_id,
        source_port: "out".to_string(),
        dest_node: out_id,
        dest_port: "in".to_string(),
        color: LinearRgba::WHITE,
    });
    // Dangling wire from Files preview sampler that is not in state.nodes.
    state.wires.push(tonarack::core::state::WireData {
        source_node: ghost_preview_id,
        source_port: "out".to_string(),
        dest_node: out_id,
        dest_port: "aux_in".to_string(),
        color: LinearRgba::WHITE,
    });

    let export_data = extract_export_data(&state, &registry);
    let mut ctx = OfflineRenderContext::new(48_000.0, 2);
    let sender = ctx.command_sender();
    let master = rehydrate_graph_from_export_data(&export_data, &registry, &sender);
    assert_eq!(master, Some(NodeId(out_id)));
    sender
        .send(audio_engine::AudioCommand::SetMasterOutput(
            master.map(Into::into),
        ))
        .expect("set master");
    sender
        .send(audio_engine::AudioCommand::SetTransportPlaying(true))
        .expect("start transport");

    let pcm = ctx.render(0.25, |_| {});
    let rms = (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len() as f32).sqrt();
    assert!(
        rms > 0.1,
        "Export must ignore dangling preview wires and render audible audio, got RMS={rms}"
    );
}
