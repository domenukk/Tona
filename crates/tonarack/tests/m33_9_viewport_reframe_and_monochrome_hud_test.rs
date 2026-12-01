//! Integration tests for M33.9:
//! 1. `WindowResized` (`1280x800` -> `1920x1080`) reframes `EurorackVibes` to higher zoom (`> 0.64`)
//!    and centers horizontally around `960px` when `!user_has_navigated`, while preserving manual
//!    pan/zoom when `user_has_navigated == true` and keeping `VirtualKeyboardRoot` centered.
//! 2. `AddModuleMenuButton` (`[+]`) and `VirtualKeyboardRoot` (outer frame, `Mode: Piano` header
//!    pill, and resting drum pads `SHK..OHH`) use calm monochrome resting colors while pressed
//!    pads (`KCK` via `F1`) glow with their category color.

use bevy::{
    input::InputPlugin,
    prelude::*,
    window::{ExitCondition, PrimaryWindow, Window, WindowPlugin, WindowResized, WindowResolution},
};
use tonarack::{
    audio::{backend::AudioBackend, graph::AudioGraph},
    core::{module::ModuleRegistry, state::TonaRackState},
    ui::{
        context_menu::ContextMenuState,
        editor::{GraphEditorWorld, GraphWorldEntity, OverlayCamera, sync_graph_scale},
        file_browser::FilesToggleButton,
        interaction::InteractionState,
        library::{
            LoadPresetEvent, Preset, calculate_graph_bounds, handle_load_preset,
            handle_window_resized_reframe,
        },
        theme::Theme,
        top_panel::{
            AddModuleMenuButton, ClearConfirmState, PresetsMenuButton, setup_top_panel,
            sync_top_panel_hud_scale,
        },
        widgets::keyboard::{
            KEYBOARD_RESTING_SLATE_BORDER, KEYBOARD_ROOT_SLATE_BORDER, KEYBOARD_WIDTH,
            KeyboardLayoutModeText, VirtualKey, VirtualKeyboardRoot, spawn_virtual_keyboard,
            sync_keyboard_hud_scale, update_virtual_keyboard,
        },
    },
};

fn build_reframe_test_app() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        InputPlugin,
        WindowPlugin {
            primary_window: None,
            exit_condition: ExitCondition::DontExit,
            close_when_requested: false,
            ..default()
        },
    ));
    app.init_asset::<Font>();
    app.init_asset::<Image>();

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    app.insert_resource(registry);
    app.init_resource::<TonaRackState>();
    app.init_resource::<AudioGraph>();
    app.init_resource::<InteractionState>();
    app.init_resource::<ContextMenuState>();
    app.init_resource::<ClearConfirmState>();
    app.init_resource::<tonarack::audio::backend::SyncState>();
    app.insert_resource(UiScale(1.0));

    let tx = audio_engine::queues::CommandQueue::new();
    app.insert_resource(AudioBackend {
        command_sender: tx,
        ..Default::default()
    });

    app.add_message::<LoadPresetEvent>();

    app.world_mut()
        .spawn((Camera2d, Camera::default(), OverlayCamera));
    let world_entity = app
        .world_mut()
        .spawn((Node::default(), GraphEditorWorld))
        .id();
    app.insert_resource(GraphWorldEntity(world_entity));

    let win_entity = app
        .world_mut()
        .spawn((
            Window {
                resolution: WindowResolution::new(1280, 800),
                ..default()
            },
            PrimaryWindow,
        ))
        .id();

    app.add_systems(Startup, (setup_top_panel, spawn_virtual_keyboard));
    app.add_systems(
        Update,
        (
            handle_load_preset,
            handle_window_resized_reframe,
            sync_graph_scale,
            sync_keyboard_hud_scale,
            sync_top_panel_hud_scale,
            update_virtual_keyboard,
        )
            .chain(),
    );

    (app, win_entity)
}

fn is_monochrome_color(color: Color) -> bool {
    let srgba = color.to_srgba();
    let max_c = srgba.red.max(srgba.green).max(srgba.blue);
    let min_c = srgba.red.min(srgba.green).min(srgba.blue);
    // Low chroma / saturation guarantees calm neutral slate/white rather than neon cyan/amber/orange.
    (max_c - min_c) < 0.20
}

#[test]
fn window_resized_reframes_eurorack_vibes_to_1920x1080_and_respects_manual_navigation() {
    let (mut app, win_entity) = build_reframe_test_app();

    // Load EurorackVibes at initial 1280x800 resolution (mimicking browser Startup before fit_canvas_to_parent).
    app.world_mut()
        .write_message(LoadPresetEvent(Preset::EurorackVibes));
    app.update();

    let initial_zoom = app.world().resource::<InteractionState>().zoom_level;
    assert!(
        (0.40..0.60).contains(&initial_zoom),
        "Initial 1280x800 zoom for EurorackVibes should fit cleanly (~0.44), got {initial_zoom:.3}"
    );
    assert!(
        !app.world()
            .resource::<InteractionState>()
            .user_has_navigated,
        "Fresh preset load must leave user_has_navigated == false"
    );

    // Emit WindowResized(1920x1080) as fit_canvas_to_parent does on Frame 1-2.
    app.world_mut().write_message(WindowResized {
        window: win_entity,
        width: 1920.0,
        height: 1080.0,
    });
    app.update();

    let reframed_zoom = app.world().resource::<InteractionState>().zoom_level;
    assert!(
        reframed_zoom > 0.64 && reframed_zoom > initial_zoom * 1.45,
        "1920x1080 WindowResized must reframe EurorackVibes above 0.64x (~1.5x initial {initial_zoom:.3}), got {reframed_zoom:.3}"
    );
    assert!(
        (app.world().resource::<UiScale>().0 - reframed_zoom).abs() < 1e-4,
        "UiScale must immediately match reframed zoom level"
    );

    let state = app.world().resource::<TonaRackState>();
    let (min_x, max_x, _, _) =
        calculate_graph_bounds(state).expect("EurorackVibes must have non-empty bounds");
    let graph_center_x = f32::midpoint(min_x, max_x);

    let world_node = app
        .world_mut()
        .query_filtered::<&Node, With<GraphEditorWorld>>()
        .single(app.world())
        .expect("GraphEditorWorld node must exist");
    let Val::Px(world_left) = world_node.left else {
        panic!(
            "GraphEditorWorld.left must be Val::Px, got {:?}",
            world_node.left
        );
    };
    let screen_center_x = (world_left + graph_center_x) * reframed_zoom;
    assert!(
        (screen_center_x - 960.0).abs() < 2.0,
        "Reframed graph horizontal center on 1920x1080 must sit at ~960px, got {screen_center_x:.2}"
    );

    // Verify VirtualKeyboardRoot is also horizontally centered on 1920px in screen space.
    let kb_node = app
        .world_mut()
        .query_filtered::<&Node, With<VirtualKeyboardRoot>>()
        .single(app.world())
        .expect("VirtualKeyboardRoot must exist");
    let Val::Px(kb_left_unscaled) = kb_node.left else {
        panic!("VirtualKeyboardRoot.left must be Val::Px");
    };
    let kb_screen_left = kb_left_unscaled * reframed_zoom;
    let expected_kb_screen_left = (1920.0 - KEYBOARD_WIDTH) * 0.5;
    assert!(
        (kb_screen_left - expected_kb_screen_left).abs() < 1.5,
        "VirtualKeyboardRoot screen left should be {expected_kb_screen_left:.1}px on 1920px viewport, got {kb_screen_left:.1}px"
    );

    // Simulate manual user pan/zoom and verify a subsequent WindowResized preserves user navigation.
    {
        let mut is = app.world_mut().resource_mut::<InteractionState>();
        is.user_has_navigated = true;
        is.zoom_level = 1.25;
        is.target_zoom_level = 1.25;
    }
    {
        let mut wq = app
            .world_mut()
            .query_filtered::<&mut Node, With<GraphEditorWorld>>();
        let mut wn = wq.single_mut(app.world_mut()).expect("world node");
        wn.left = Val::Px(-412.0);
        wn.top = Val::Px(137.0);
    }

    app.world_mut().write_message(WindowResized {
        window: win_entity,
        width: 1600.0,
        height: 900.0,
    });
    app.update();

    let post_manual_zoom = app.world().resource::<InteractionState>().zoom_level;
    assert!(
        (post_manual_zoom - 1.25).abs() < 1e-4,
        "Manual zoom_level=1.25 must be preserved across WindowResized when user_has_navigated == true, got {post_manual_zoom}"
    );
    let post_manual_world = app
        .world_mut()
        .query_filtered::<&Node, With<GraphEditorWorld>>()
        .single(app.world())
        .expect("world node");
    assert_eq!(post_manual_world.left, Val::Px(-412.0));
    assert_eq!(post_manual_world.top, Val::Px(137.0));
}

#[test]
fn add_module_button_and_virtual_keyboard_use_monochrome_resting_palette_with_active_pad_glow() {
    let (mut app, _) = build_reframe_test_app();
    app.update();

    // 1. AddModuleMenuButton ([+]) matches FilesToggleButton and PresetsMenuButton monochrome resting style.
    let add_bg = app
        .world_mut()
        .query_filtered::<&BackgroundColor, With<AddModuleMenuButton>>()
        .single(app.world())
        .expect("AddModuleMenuButton must exist")
        .0;
    let files_bg = app
        .world_mut()
        .query_filtered::<&BackgroundColor, With<FilesToggleButton>>()
        .single(app.world())
        .expect("FilesToggleButton must exist")
        .0;
    let presets_bg = app
        .world_mut()
        .query_filtered::<&BackgroundColor, With<PresetsMenuButton>>()
        .single(app.world())
        .expect("PresetsMenuButton must exist")
        .0;

    assert_eq!(
        add_bg, files_bg,
        "AddModuleMenuButton resting background must match monochrome FilesToggleButton"
    );
    assert_eq!(
        add_bg, presets_bg,
        "AddModuleMenuButton resting background must match monochrome PresetsMenuButton"
    );
    assert!(
        is_monochrome_color(add_bg),
        "AddModuleMenuButton resting background must be monochrome, got {add_bg:?}"
    );

    // 2. VirtualKeyboardRoot outer frame border is calm subtle slate (not neon cyan).
    let kb_border = app
        .world_mut()
        .query_filtered::<&BorderColor, With<VirtualKeyboardRoot>>()
        .single(app.world())
        .expect("VirtualKeyboardRoot must exist");
    assert_eq!(kb_border.top, KEYBOARD_ROOT_SLATE_BORDER);
    assert!(is_monochrome_color(kb_border.top));

    // 3. Mode: Piano header button text is monochrome Theme::TEXT_PRIMARY (not bright amber).
    let mode_text_color = app
        .world_mut()
        .query_filtered::<&TextColor, With<KeyboardLayoutModeText>>()
        .single(app.world())
        .expect("KeyboardLayoutModeText must exist")
        .0;
    assert_eq!(mode_text_color, Theme::TEXT_PRIMARY);
    assert!(is_monochrome_color(mode_text_color));

    // 4. All 16 drum pads (SHK..OHH) have calm monochrome resting borders at rest,
    //    and pressing F1 lights KCK (note_index == 0) with its vivid category orange!
    for (vkey, bg, border) in app
        .world_mut()
        .query::<(&VirtualKey, &BackgroundColor, &BorderColor)>()
        .iter(app.world())
    {
        if vkey.note_index < 16 {
            assert_eq!(border.top, KEYBOARD_RESTING_SLATE_BORDER);
            assert!(
                is_monochrome_color(border.top),
                "Unpressed pad {} border must be monochrome slate, got {:?}",
                vkey.note_index,
                border.top
            );
            assert!(
                is_monochrome_color(bg.0),
                "Unpressed pad {} background must be monochrome slate, got {:?}",
                vkey.note_index,
                bg.0
            );
        }
    }

    for (mut node, mut vis) in app
        .world_mut()
        .query_filtered::<
            (&mut Node, &mut Visibility),
            With<tonarack::ui::widgets::keyboard::VirtualKeyboardRoot>,
        >()
        .iter_mut(app.world_mut())
    {
        node.display = Display::Flex;
        *vis = Visibility::Inherited;
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::F1);
    app.update();

    let mut found_kck_glow = false;
    for (vkey, bg, _) in app
        .world_mut()
        .query::<(&VirtualKey, &BackgroundColor, &BorderColor)>()
        .iter(app.world())
    {
        if vkey.note_index == 0 {
            let srgba = bg.0.to_srgba();
            assert!(
                srgba.red > 0.9 && srgba.green < 0.6,
                "Pressed KCK pad (F1) must glow vividly with its category orange color, got {srgba:?}"
            );
            found_kck_glow = true;
        }
    }
    assert!(found_kck_glow, "Must find KCK pad (note_index == 0)");
}
