//! Regression suite for M24.3 (`iter495`):
//! 1. Zoom-invariant (`UiScale`) context menus across `Wire`, `Node`, `Port`, and `Parameter` variants,
//!    with logical window clamping applied prior to inverse scaling.
//! 2. `KeyCode::Escape` dismissal across ALL `MenuContext` variants (`Wire`, `Node`, `Port`, `Parameter`, `Global`).
//! 3. Zoom-invariant `TopPanel` and `VirtualKeyboardRoot` HUD scaling under `UiScale` plus clean
//!    `"Drum Pads & Piano"` header title casing.

use bevy::{
    input::{
        ButtonState, InputPlugin,
        keyboard::{Key, KeyboardInput, NativeKey},
    },
    prelude::*,
    text::FontSize,
    window::{ExitCondition, PrimaryWindow, Window, WindowPlugin, WindowResolution},
};
use tonarack::{
    audio::graph::NodeId,
    core::module::ModuleRegistry,
    ui::{
        context_menu::{
            ContextMenu, ContextMenuDialog, ContextMenuItem, ContextMenuState, MenuContext,
            handle_context_menu_input, update_context_menu_ui,
        },
        editor::OverlayCamera,
        top_panel::{
            BpmDisplay, ClearConfirmState, FileMenu, FileMenuButton, TopPanel, setup_top_panel,
            sync_top_panel_hud_scale,
        },
        widgets::keyboard::{
            KeyboardHoldButton, KeyboardToggleButton, PianoKeybedContainer, VirtualKey,
            VirtualKeyboardRoot, spawn_virtual_keyboard, sync_keyboard_hud_scale,
        },
    },
};

fn build_headless_hud_app() -> App {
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
    app.init_resource::<ModuleRegistry>();
    app.init_resource::<ContextMenuState>();
    app.init_resource::<ClearConfirmState>();
    app.insert_resource(UiScale(1.0));
    app.world_mut()
        .spawn((Camera2d, Camera::default(), OverlayCamera));
    app.world_mut().spawn((
        Window {
            resolution: WindowResolution::new(1600, 900),
            ..default()
        },
        PrimaryWindow,
    ));
    app
}

#[test]
fn wire_and_non_global_context_menus_scale_inversely_under_uiscale_and_clamp_in_window_coords() {
    let mut app = build_headless_hud_app();
    app.add_systems(Update, update_context_menu_ui);

    let wire_entity = app.world_mut().spawn_empty().id();
    app.insert_resource(UiScale(0.5));
    app.insert_resource(ContextMenuState {
        is_open: true,
        position: Vec2::new(720.0, 450.0),
        context: MenuContext::Wire {
            entity: wire_entity,
        },
        ..default()
    });

    app.update();

    let mut dialog_q = app
        .world_mut()
        .query_filtered::<&Node, With<ContextMenuDialog>>();
    let dialog_node = dialog_q
        .single(app.world())
        .expect("Wire context menu should spawn one positioned ContextMenuDialog node");

    assert_eq!(dialog_node.left, Val::Px(1440.0));
    assert_eq!(dialog_node.top, Val::Px(900.0));
    assert_eq!(dialog_node.width, Val::Px(300.0));
    assert_eq!(dialog_node.padding, UiRect::all(Val::Px(8.0)));

    let mut item_q = app
        .world_mut()
        .query_filtered::<(&Node, &Children), With<ContextMenuItem>>();
    let (btn_node, btn_children) = item_q
        .single(app.world())
        .expect("Wire context menu should spawn Delete Wire button");
    assert_eq!(btn_node.height, Val::Px(56.0));
    let text_font = btn_children
        .iter()
        .find_map(|child| app.world().get::<TextFont>(child))
        .expect("Delete Wire button should have TextFont child");
    assert_eq!(text_font.font_size, FontSize::Px(28.0));
    let has_icon = btn_children.iter().any(|child| {
        app.world()
            .get::<tonarack::ui::widgets::svg_icons::SvgIcon>(child)
            .is_some()
    });
    assert!(
        has_icon,
        "Delete Wire button should have leading SvgIcon child"
    );

    // Verify Node, Port, and Parameter widths scale inversely under UiScale(0.5),
    // and bottom-right cursor coordinates clamp inside (1600, 900) BEFORE multiplying by inv_scale (2.0).
    let dummy_node = NodeId(uuid::Uuid::nil());
    app.insert_resource(ContextMenuState {
        is_open: true,
        position: Vec2::new(1550.0, 890.0),
        context: MenuContext::Port {
            node_id: dummy_node,
            pin: "audio_out".to_string(),
            entity: wire_entity,
        },
        ..default()
    });
    app.update();

    let port_dialog = dialog_q
        .single(app.world())
        .expect("Port context menu should spawn one positioned ContextMenuDialog node");
    // Clamped in 1600x900 window coords for width=200, height=68:
    // x = 1600 - 200 - 10 = 1390 -> * 2.0 = 2780
    // y = 900 - 68 - 10 = 822 -> * 2.0 = 1644
    assert_eq!(port_dialog.width, Val::Px(400.0));
    assert_eq!(port_dialog.left, Val::Px(2780.0));
    assert_eq!(port_dialog.top, Val::Px(1644.0));

    app.insert_resource(ContextMenuState {
        is_open: true,
        position: Vec2::new(300.0, 200.0),
        context: MenuContext::Node {
            node_id: dummy_node,
            entity: wire_entity,
            name: "Oscillator".to_string(),
            description: " Band-limited synth oscillator ".to_string(),
        },
        ..default()
    });
    app.update();
    let node_dialog = dialog_q
        .single(app.world())
        .expect("Node context menu should spawn one positioned ContextMenuDialog node");
    assert_eq!(node_dialog.width, Val::Px(512.0));
    assert_eq!(node_dialog.left, Val::Px(600.0));
    assert_eq!(node_dialog.top, Val::Px(400.0));

    app.insert_resource(ContextMenuState {
        is_open: true,
        position: Vec2::new(320.0, 240.0),
        context: MenuContext::Parameter {
            node_id: dummy_node,
            entity: wire_entity,
            param_name: "cutoff".to_string(),
            label: "Cutoff".to_string(),
        },
        ..default()
    });
    app.update();
    let param_dialog = dialog_q
        .single(app.world())
        .expect("Parameter context menu should spawn one positioned ContextMenuDialog node");
    assert_eq!(param_dialog.width, Val::Px(400.0));
    assert_eq!(param_dialog.left, Val::Px(640.0));
    assert_eq!(param_dialog.top, Val::Px(480.0));
}

#[test]
fn escape_closes_wire_node_port_parameter_and_global_context_menus() {
    let mut app = build_headless_hud_app();
    app.add_systems(
        Update,
        (handle_context_menu_input, update_context_menu_ui).chain(),
    );

    let entity = app.world_mut().spawn_empty().id();
    let node_id = NodeId(uuid::Uuid::nil());
    let contexts = [
        MenuContext::Wire { entity },
        MenuContext::Node {
            node_id,
            entity,
            name: "Filter".to_string(),
            description: "ZDF filter".to_string(),
        },
        MenuContext::Port {
            node_id,
            pin: "in".to_string(),
            entity,
        },
        MenuContext::Parameter {
            node_id,
            entity,
            param_name: "resonance".to_string(),
            label: "Resonance".to_string(),
        },
        MenuContext::Global,
    ];

    // 1. Verify full PreUpdate -> Update KeyboardInput Escape event closes all 5 MenuContext variants.
    for context in &contexts {
        app.insert_resource(ContextMenuState {
            is_open: true,
            position: Vec2::new(400.0, 300.0),
            context: context.clone(),
            ..default()
        });
        app.update();

        let menu_count = app
            .world_mut()
            .query_filtered::<Entity, With<ContextMenu>>()
            .iter(app.world())
            .count();
        assert!(
            menu_count > 0,
            "Context menu should be spawned for variant {context:?}"
        );

        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Escape,
            logical_key: Key::Escape,
            state: ButtonState::Pressed,
            window: Entity::PLACEHOLDER,
            repeat: false,
            text: None,
        });
        // Ensure an unrelated release does not reopen or interfere.
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::KeyA,
            logical_key: Key::Unidentified(NativeKey::Unidentified),
            state: ButtonState::Released,
            window: Entity::PLACEHOLDER,
            repeat: false,
            text: None,
        });

        app.update();
        assert!(
            !app.world().resource::<ContextMenuState>().is_open,
            "Escape KeyboardInput must dismiss open context menu for variant {context:?}"
        );
        let remaining = app
            .world_mut()
            .query_filtered::<Entity, With<ContextMenu>>()
            .iter(app.world())
            .count();
        assert_eq!(
            remaining, 0,
            "ContextMenu entities must despawn after Escape for variant {context:?}"
        );

        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Escape,
            logical_key: Key::Escape,
            state: ButtonState::Released,
            window: Entity::PLACEHOLDER,
            repeat: false,
            text: None,
        });
        app.update();
    }

    // 2. Verify direct ButtonInput<KeyCode>::just_pressed(KeyCode::Escape) (without KeyboardInput message)
    // also closes all 5 MenuContext variants.
    for context in contexts {
        app.insert_resource(ContextMenuState {
            is_open: true,
            position: Vec2::new(400.0, 300.0),
            context: context.clone(),
            ..default()
        });
        app.world_mut().run_schedule(Update);

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.world_mut().run_schedule(Update);

        assert!(
            !app.world().resource::<ContextMenuState>().is_open,
            "ButtonInput::just_pressed(Escape) must dismiss open context menu for variant {context:?}"
        );
        let remaining = app
            .world_mut()
            .query_filtered::<Entity, With<ContextMenu>>()
            .iter(app.world())
            .count();
        assert_eq!(
            remaining, 0,
            "ContextMenu entities must despawn after ButtonInput Escape for variant {context:?}"
        );

        let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        kb.release(KeyCode::Escape);
        kb.clear();
    }
}

#[test]
fn top_panel_and_virtual_keyboard_scale_inversely_under_uiscale_with_title_case_header() {
    let mut app = build_headless_hud_app();
    app.add_systems(Startup, (setup_top_panel, spawn_virtual_keyboard));
    app.add_systems(Update, (sync_top_panel_hud_scale, sync_keyboard_hud_scale));

    // Initial tick at UiScale(1.0)
    app.update();

    let all_texts: Vec<String> = app
        .world_mut()
        .query::<&Text>()
        .iter(app.world())
        .map(|t| t.0.clone())
        .collect();
    assert!(
        all_texts.iter().any(|t| t == "Drum Pads & Piano"),
        "Virtual keyboard header should use clean title case 'Drum Pads & Piano', got {all_texts:?}"
    );
    assert!(
        !all_texts.iter().any(|t| t.contains("DRUM PADS")),
        "All-caps 'DRUM PADS & 2-OCTAVE PIANO' header must be removed"
    );

    // Zoom out to overview scale UiScale(0.5) -> inv_scale == 2.0
    app.insert_resource(UiScale(0.5));
    app.update();

    // 1. Verify TopPanel root, buttons, dropdowns, and BPM readout scaled by 2.0
    let top_node = app
        .world_mut()
        .query_filtered::<&Node, With<TopPanel>>()
        .single(app.world())
        .expect("TopPanel root must exist");
    assert_eq!(top_node.right, Val::Px(20.0));
    assert_eq!(top_node.top, Val::Px(20.0));
    assert_eq!(top_node.column_gap, Val::Px(12.0));
    assert_eq!(top_node.padding, UiRect::axes(Val::Px(16.0), Val::Px(10.0)));

    let file_btn_node = app
        .world_mut()
        .query_filtered::<&Node, With<FileMenuButton>>()
        .single(app.world())
        .expect("FileMenuButton must exist");
    assert_eq!(file_btn_node.width, Val::Px(84.0));
    assert_eq!(file_btn_node.height, Val::Px(72.0));

    let file_menu_node = app
        .world_mut()
        .query_filtered::<&Node, With<FileMenu>>()
        .single(app.world())
        .expect("FileMenu dropdown must exist");
    assert_eq!(
        file_menu_node.width,
        Val::Px(tonarack::ui::top_panel::DROPDOWN_MENU_WIDTH_PX * 2.0)
    );
    assert_eq!(file_menu_node.display, Display::None);

    let (bpm_node, bpm_font, bpm_parent) = app
        .world_mut()
        .query_filtered::<(&Node, &TextFont, &ChildOf), With<BpmDisplay>>()
        .single(app.world())
        .expect("BpmDisplay must exist");
    assert_eq!(bpm_node.width, Val::Auto);
    assert_eq!(bpm_font.font_size, FontSize::Px(24.4));
    let bpm_oled_node = app
        .world()
        .get::<Node>(bpm_parent.0)
        .expect("BpmDisplay OLED parent container must exist");
    assert_eq!(bpm_oled_node.width, Val::Px(108.0));
    assert_eq!(bpm_oled_node.min_width, Val::Px(84.0));

    // 2. Verify VirtualKeyboardRoot, toggle buttons, pads, piano keys, and header pills scaled by 2.0
    let kb_root = app
        .world_mut()
        .query_filtered::<&Node, With<VirtualKeyboardRoot>>()
        .single(app.world())
        .expect("VirtualKeyboardRoot must exist");
    assert_eq!(kb_root.width, Val::Px(1472.0));
    assert_eq!(kb_root.bottom, Val::Px(28.0));
    // Centered on 1600px window: ((1600 - 736) * 0.5) * 2.0 == 864.0 (864 * 0.5 == 432 screen px)
    assert_eq!(kb_root.left, Val::Px(864.0));
    assert_eq!(kb_root.padding, UiRect::all(Val::Px(20.0)));

    // Only the single canonical TopPanel KeyboardToggleButton must exist (no duplicate floating pill).
    let toggle_node = app
        .world_mut()
        .query_filtered::<&Node, With<KeyboardToggleButton>>()
        .single(app.world())
        .expect("Single canonical TopPanel KeyboardToggleButton must exist");
    assert_eq!(toggle_node.width, Val::Px(84.0));
    assert_eq!(toggle_node.height, Val::Px(72.0));

    let hold_btn_node = app
        .world_mut()
        .query_filtered::<&Node, With<KeyboardHoldButton>>()
        .single(app.world())
        .expect("KeyboardHoldButton must exist");
    assert_eq!(hold_btn_node.padding, UiRect::horizontal(Val::Px(8.0)));

    let piano_bed = app
        .world_mut()
        .query_filtered::<&Node, With<PianoKeybedContainer>>()
        .single(app.world())
        .expect("PianoKeybedContainer must exist");
    assert_eq!(piano_bed.height, Val::Px(248.0));

    let mut pad_count = 0usize;
    let mut white_key_count = 0usize;
    let mut black_key_count = 0usize;
    for (node, vkey) in app
        .world_mut()
        .query::<(&Node, &VirtualKey)>()
        .iter(app.world())
    {
        if vkey.note_index < 16 {
            assert_eq!(node.width, Val::Px(56.0));
            assert!(matches!(node.height, Val::Px(h) if h >= 56.0));
            pad_count += 1;
        } else if (100..200).contains(&vkey.note_index) {
            assert!(matches!(node.width, Val::Px(w) if w >= 58.0));
            assert_eq!(node.height, Val::Px(248.0));
            white_key_count += 1;
        } else if vkey.note_index >= 200 {
            assert!(matches!(node.width, Val::Px(w) if w >= 36.0));
            assert!(matches!(node.height, Val::Px(h) if h >= 148.0));
            black_key_count += 1;
        }
    }
    assert_eq!(pad_count, 16);
    assert_eq!(white_key_count, 15);
    assert_eq!(black_key_count, 10);

    // Return to UiScale(1.0) and verify exact 1:1 restoration without drift
    app.insert_resource(UiScale(1.0));
    app.update();

    let top_restored = app
        .world_mut()
        .query_filtered::<&Node, With<TopPanel>>()
        .single(app.world())
        .expect("TopPanel root must exist");
    assert_eq!(top_restored.right, Val::Px(10.0));
    assert_eq!(top_restored.top, Val::Px(10.0));

    let kb_restored = app
        .world_mut()
        .query_filtered::<&Node, With<VirtualKeyboardRoot>>()
        .single(app.world())
        .expect("VirtualKeyboardRoot must exist");
    assert_eq!(kb_restored.width, Val::Px(736.0));
    assert_eq!(kb_restored.left, Val::Px(432.0));
}
