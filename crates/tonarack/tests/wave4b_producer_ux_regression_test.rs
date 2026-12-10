//! Wave 4B Producer Dogfooding & Visual/UX Polish Regression Suite:
//! 1. Custom Eurorack rack building, cable routing, `NodeBypassButton` whole-card dimming +
//!    `NodeHeaderAccent` semantic category color restoration, `CollapseToggle` same-frame `+`/`-`
//!    and `SvgIconKind` hydration, Add-Module `ContextMenu` Z-index above `VirtualKeyboardRoot`,
//!    `KeyZ` + `Space` suppression while modal open, and polyphonic chord play once closed.
//! 2. `LibraryBrowserModal` zoom-invariant `UiScale` scaling across `0.35x`..`1.0x`, `Presets`
//!    top-bar button open/close toggle (no duplicate stacked modals), and `Escape` dismissal.
//! 3. `PolysynthShowcase` and `AllModulesShowcase` non-overlapping node framing (`Poly Synth` &
//!    `Synth` wide performance pad bounds) + `Preset::from_query` resolution across all 44 presets.

use bevy::{
    ecs::system::SystemState,
    input::{
        ButtonState, InputPlugin,
        keyboard::{Key, KeyboardInput},
    },
    prelude::*,
    text::FontSize,
    window::{ExitCondition, PrimaryWindow, Window, WindowPlugin, WindowResolution},
};
use tonarack::{
    audio::{
        backend::AudioBackend,
        graph::{AudioGraph, NodeId, Wire},
    },
    core::{
        events::AppEvent,
        module::ModuleRegistry,
        state::{NodeData, NodeMetadata, TonaRackState},
    },
    modules::keyboard_input::logic::KeyboardMusicPlugin,
    ui::{
        context_menu::{
            CONTEXT_MENU_BACKDROP_Z_INDEX, CONTEXT_MENU_DIALOG_Z_INDEX, ContextMenuBackdrop,
            ContextMenuDialog, ContextMenuState, MenuContext, update_context_menu_ui,
        },
        editor::OverlayCamera,
        interaction::InteractionState,
        keybindings::{ActionEvent, KeybindingsPlugin},
        library::{Preset, resolve_preset_node_overlaps},
        library_browser::{
            LibraryBrowserModal, LibraryBrowserWindow, LibraryCardTitle, LibrarySearchQuery,
            handle_library_browser_search_input, spawn_library_browser_modal,
            sync_library_browser_hud_scale,
        },
        top_panel::{ClearConfirmState, PresetsMenuButton, TopPanelPlugin},
        ui_actions::{SpawnNodeParams, spawn_node_core},
        widgets::{
            blocks_lens::{BlocksLensPlugin, NodeBypassButton, NodeBypassed},
            expansion::NodeExpansionPlugin,
            keyboard::{
                KEYBOARD_Z_INDEX, VirtualKey, VirtualKeyboardRoot, spawn_virtual_keyboard,
                update_virtual_keyboard,
            },
            knob::KnobPlugin,
            node::{
                CollapseToggle, NodeBody, NodeCollapsed, NodeHeader, NodeHeaderAccent,
                NodeViewport, handle_collapse_toggle, module_header_accent,
                sync_node_collapse_button_text, update_node_collapse_visuals,
            },
            ports::PortPlugin,
            svg_icons::{SvgIcon, SvgIconKind, SvgIconsPlugin},
        },
    },
};
use vut::Interaction;

type TestSpawnState<'w, 's> = SystemState<(
    Commands<'w, 's>,
    Res<'w, AssetServer>,
    ResMut<'w, TonaRackState>,
    Res<'w, ModuleRegistry>,
)>;

fn build_dogfood_eurorack_app() -> (App, Entity) {
    let mut app = App::new();
    let asset_dir = tonarack::resolve_asset_dir();
    app.init_resource::<InteractionState>()
        .init_resource::<ContextMenuState>()
        .init_resource::<ClearConfirmState>()
        .insert_resource(UiScale(1.0))
        .add_plugins((
            MinimalPlugins,
            bevy::transform::TransformPlugin,
            InputPlugin,
            AssetPlugin {
                file_path: asset_dir,
                ..default()
            },
            WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                close_when_requested: false,
                ..default()
            },
        ))
        .init_asset::<Shader>()
        .init_asset::<Image>()
        .init_asset::<Font>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<ColorMaterial>>()
        .init_resource::<Assets<TextureAtlasLayout>>()
        .init_resource::<TonaRackState>()
        .init_resource::<AudioGraph>()
        .init_resource::<tonarack::audio::music::Transport>()
        .add_message::<AppEvent>()
        .add_message::<tonarack::audio::persistence::SaveGraphEvent>()
        .add_message::<tonarack::audio::persistence::CollectAndSaveEvent>()
        .add_message::<tonarack::audio::persistence::LoadGraphEvent>()
        .add_message::<tonarack::audio::persistence::ClearGraphEvent>()
        .add_message::<tonarack::audio::persistence::ExportEvent>()
        .add_message::<tonarack::ui::undo::UndoEvent>()
        .add_message::<tonarack::ui::undo::RedoEvent>();

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    app.insert_resource(registry);

    let tx = audio_engine::queues::CommandQueue::new();
    app.insert_resource(AudioBackend {
        command_sender: tx,
        ..Default::default()
    });

    app.add_plugins((
        bevy::text::TextPlugin,
        bevy::picking::DefaultPickingPlugins,
        bevy::ui::UiPlugin,
        PortPlugin,
        KnobPlugin,
        NodeExpansionPlugin,
        BlocksLensPlugin,
        SvgIconsPlugin,
        KeyboardMusicPlugin,
        KeybindingsPlugin,
        TopPanelPlugin,
    ));

    let overlay_cam = app
        .world_mut()
        .spawn((
            Camera2d,
            Camera::default(),
            OverlayCamera,
            bevy::ui::IsDefaultUiCamera,
        ))
        .id();
    app.world_mut().spawn((
        Window {
            resolution: WindowResolution::new(1600, 900),
            ..default()
        },
        PrimaryWindow,
    ));

    app.add_systems(Startup, spawn_virtual_keyboard);
    app.add_systems(
        Update,
        (
            (
                handle_collapse_toggle,
                ApplyDeferred,
                update_node_collapse_visuals,
                sync_node_collapse_button_text,
            )
                .chain(),
            update_context_menu_ui,
            update_virtual_keyboard,
            handle_library_browser_search_input,
            sync_library_browser_hud_scale,
        ),
    );

    (app, overlay_cam)
}

fn spawn_eurorack_module(app: &mut App, module_name: &str, pos: Vec2) -> (NodeId, Entity) {
    let node_id = NodeId::new();
    {
        let mut sys: TestSpawnState = SystemState::new(app.world_mut());
        let (mut commands, asset_server, mut state, registry) =
            sys.get_mut(app.world_mut()).expect("system state");
        let default_state = registry
            .get(module_name)
            .unwrap_or_else(|| panic!("registered module {module_name}"))
            .default_state();
        state.nodes.insert(
            node_id.0,
            NodeData {
                state: default_state,
                position: pos,
                metadata: NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );
        spawn_node_core(
            &mut commands,
            &asset_server,
            SpawnNodeParams::<std::collections::hash_map::RandomState> {
                registry: &registry,
                name: module_name,
                display_name: None,
                pos,
                node_id,
                parent: None,
                initial_settings: None,
                node_data: None,
            },
        );
        sys.apply(app.world_mut());
    }
    for _ in 0..4 {
        app.update();
    }
    let root = app
        .world_mut()
        .query_filtered::<(Entity, &NodeId), With<NodeViewport>>()
        .iter(app.world())
        .find_map(|(ent, id)| (*id == node_id).then_some(ent))
        .expect("NodeViewport root");
    (node_id, root)
}

fn collect_descendants(world: &World, root: Entity) -> Vec<Entity> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(curr) = stack.pop() {
        out.push(curr);
        if let Some(children) = world.get::<Children>(curr) {
            stack.extend(children.iter());
        }
    }
    out
}

fn press_vut_button(app: &mut App, btn: Entity) {
    *app.world_mut()
        .get_mut::<Interaction>(btn)
        .expect("button Interaction component") = Interaction::Pressed;
    app.world_mut().run_schedule(Update);
    if let Some(mut inter) = app.world_mut().get_mut::<Interaction>(btn) {
        *inter = Interaction::None;
    }
    app.update();
}

#[test]
fn use_case_1_custom_eurorack_patch_bypass_collapse_and_modal_keyboard_ergonomics() {
    let (mut app, _overlay_cam) = build_dogfood_eurorack_app();
    app.update();

    // 1. Spawn full custom Eurorack rack (Sequencer -> Poly Synth -> Ladder Filter + LFO -> Reverb -> Mixer -> Output)
    let (seq_id, seq_root) =
        spawn_eurorack_module(&mut app, "Universal Sequencer", Vec2::new(40.0, 40.0));
    let (synth_id, synth_root) =
        spawn_eurorack_module(&mut app, "Poly Synth", Vec2::new(40.0, 320.0));
    let (lfo_id, _lfo_root) = spawn_eurorack_module(&mut app, "LFO", Vec2::new(40.0, 620.0));
    let (flt_id, flt_root) =
        spawn_eurorack_module(&mut app, "Ladder Filter", Vec2::new(560.0, 320.0));
    let (cho_id, cho_root) = spawn_eurorack_module(&mut app, "Chorus", Vec2::new(740.0, 320.0));
    let (rev_id, _rev_root) = spawn_eurorack_module(&mut app, "Reverb", Vec2::new(920.0, 320.0));
    let (mix_id, _mix_root) = spawn_eurorack_module(&mut app, "Mixer", Vec2::new(1260.0, 320.0));
    let (out_id, _out_root) = spawn_eurorack_module(&mut app, "Output", Vec2::new(1600.0, 320.0));

    // Patch audio + modulation cables
    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        for (src, s_pin, dst, d_pin) in [
            (seq_id, "midi_out_0", synth_id, "in"),
            (synth_id, "out", flt_id, "in"),
            (lfo_id, "out", flt_id, "cutoff"),
            (flt_id, "out", cho_id, "in"),
            (cho_id, "out", rev_id, "in"),
            (rev_id, "out", mix_id, "in0"),
            (mix_id, "out", out_id, "in"),
        ] {
            graph.add_wire(Wire {
                source_node: src,
                source_pin: s_pin.to_string(),
                target_node: dst,
                target_pin: d_pin.to_string(),
            });
        }
        assert_eq!(graph.wires.len(), 7);
    }

    // Verify Universal Sequencer header uses Sequencer Emerald (distinct from Filter Vermilion)
    let seq_header = collect_descendants(app.world(), seq_root)
        .into_iter()
        .find(|&e| app.world().get::<NodeHeader>(e).is_some())
        .expect("Sequencer NodeHeader");
    let expected_seq = module_header_accent("Universal Sequencer");
    assert_eq!(
        app.world().get::<NodeHeaderAccent>(seq_header).unwrap().0,
        expected_seq
    );
    assert_eq!(expected_seq, Color::srgb(0.0, 0.62, 0.38));

    let flt_desc = collect_descendants(app.world(), flt_root);
    let flt_header = flt_desc
        .iter()
        .copied()
        .find(|&e| app.world().get::<NodeHeader>(e).is_some())
        .expect("Filter NodeHeader");
    let expected_filter = module_header_accent("Ladder Filter");
    assert_eq!(expected_filter, Color::srgb(0.88, 0.17, 0.15));
    assert_ne!(expected_seq, expected_filter);
    assert_eq!(
        app.world().get::<BorderColor>(flt_header).unwrap().top,
        expected_filter
    );

    // 2. Toggle Bypass on Ladder Filter -> verify whole-card dimming + frozen lens, then un-bypass -> verify NodeHeaderAccent restored
    let bypass_btn = flt_desc
        .iter()
        .copied()
        .find(|&e| app.world().get::<NodeBypassButton>(e).is_some())
        .expect("Filter NodeBypassButton");
    press_vut_button(&mut app, bypass_btn);

    let palette = tonarack::ui::theme::WorkspaceThemeMode::resolve(
        app.world()
            .get_resource::<tonarack::ui::theme::WorkspaceThemeMode>(),
    )
    .palette();
    assert!(app.world().get::<NodeBypassed>(flt_root).is_some());
    assert_eq!(
        app.world().get::<BackgroundColor>(flt_root).unwrap().0,
        palette.bypassed_surface
    );
    assert_eq!(
        app.world().get::<BorderColor>(flt_header).unwrap().top,
        palette.bypassed_border
    );

    // Also bypass Chorus (BlocksLensArchetype::GearClock) and verify its lens bars freeze to palette.bypassed_bar
    let cho_desc = collect_descendants(app.world(), cho_root);
    let cho_bypass_btn = cho_desc
        .iter()
        .copied()
        .find(|&e| app.world().get::<NodeBypassButton>(e).is_some())
        .expect("Chorus NodeBypassButton");
    press_vut_button(&mut app, cho_bypass_btn);
    let any_frozen = cho_desc.iter().any(|&e| {
        app.world()
            .get::<tonarack::ui::widgets::blocks_lens::BlocksLensBar>(e)
            .is_some()
            && app.world().get::<BackgroundColor>(e).unwrap().0 == palette.bypassed_bar
    });
    assert!(
        any_frozen,
        "Bypassed Chorus lens bars must freeze to palette.bypassed_bar"
    );
    press_vut_button(&mut app, cho_bypass_btn);

    // Un-bypass and verify exact Filter NodeHeaderAccent restoration
    press_vut_button(&mut app, bypass_btn);

    assert!(app.world().get::<NodeBypassed>(flt_root).is_none());
    assert_eq!(
        app.world().get::<BorderColor>(flt_header).unwrap().top,
        expected_filter,
        "Un-bypassing Ladder Filter must restore its exact NodeHeaderAccent border"
    );

    // 3. Collapse and expand Poly Synth -> verify same-frame +/- text and SvgIconKind hydration
    let synth_desc = collect_descendants(app.world(), synth_root);
    let collapse_btn = synth_desc
        .iter()
        .copied()
        .find(|&e| app.world().get::<CollapseToggle>(e).is_some())
        .expect("Poly Synth CollapseToggle");
    let synth_body = synth_desc
        .iter()
        .copied()
        .find(|&e| app.world().get::<NodeBody>(e).is_some())
        .expect("Poly Synth NodeBody");

    *app.world_mut()
        .get_mut::<Interaction>(collapse_btn)
        .unwrap() = Interaction::Pressed;
    app.world_mut().run_schedule(Update); // Single Update frame!
    assert!(app.world().get::<NodeCollapsed>(synth_root).is_some());
    assert_eq!(
        app.world().get::<Node>(synth_body).unwrap().display,
        Display::None
    );
    let toggle_children: Vec<Entity> = app
        .world()
        .get::<Children>(collapse_btn)
        .unwrap()
        .iter()
        .collect();
    assert!(
        toggle_children
            .iter()
            .any(|&c| app.world().get::<Text>(c).is_some_and(|t| t.0 == "+"))
    );
    assert!(
        toggle_children.iter().any(|&c| app
            .world()
            .get::<SvgIcon>(c)
            .is_some_and(|ic| ic.kind == SvgIconKind::ExpandPlus)),
        "CollapseToggle must update SvgIconKind to ExpandPlus in the same frame"
    );

    *app.world_mut()
        .get_mut::<Interaction>(collapse_btn)
        .unwrap() = Interaction::None;
    app.update();
    press_vut_button(&mut app, collapse_btn);
    assert!(app.world().get::<NodeCollapsed>(synth_root).is_none());
    assert_eq!(
        app.world().get::<Node>(synth_body).unwrap().display,
        Display::Flex
    );
    assert!(toggle_children.iter().any(|&c| {
        app.world()
            .get::<SvgIcon>(c)
            .is_some_and(|ic| ic.kind == SvgIconKind::CollapseMinus)
    }));

    // 4. Open VirtualKeyboard + Add-Module Context Menu -> verify Z-index above keyboard AND KeyZ + Space suppressed
    {
        let mut q = app
            .world_mut()
            .query_filtered::<(&mut Visibility, &GlobalZIndex), With<VirtualKeyboardRoot>>();
        let (mut vis, kb_z) = q.single_mut(app.world_mut()).expect("VirtualKeyboardRoot");
        *vis = Visibility::Visible;
        assert_eq!(kb_z.0, KEYBOARD_Z_INDEX);
    }
    {
        let mut cm = app.world_mut().resource_mut::<ContextMenuState>();
        cm.is_open = true;
        cm.position = Vec2::new(600.0, 360.0);
        cm.context = MenuContext::Global;
    }
    app.update();

    let backdrop_z = app
        .world_mut()
        .query_filtered::<&GlobalZIndex, With<ContextMenuBackdrop>>()
        .single(app.world())
        .expect("ContextMenuBackdrop")
        .0;
    let dialog_z = app
        .world_mut()
        .query_filtered::<&GlobalZIndex, With<ContextMenuDialog>>()
        .single(app.world())
        .expect("ContextMenuDialog")
        .0;
    assert_eq!(backdrop_z, CONTEXT_MENU_BACKDROP_Z_INDEX);
    assert_eq!(dialog_z, CONTEXT_MENU_DIALOG_Z_INDEX);
    assert!(dialog_z > backdrop_z && backdrop_z > KEYBOARD_Z_INDEX);

    // Press KeyZ and Space while Add-Module modal is open -> neither VirtualKey glow nor PlayPause should fire
    {
        let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        kb.press(KeyCode::KeyZ);
        kb.press(KeyCode::Space);
    }
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::KeyZ,
        logical_key: Key::Character("z".into()),
        state: ButtonState::Pressed,
        window: Entity::PLACEHOLDER,
        repeat: false,
        text: Some("z".into()),
    });
    app.update();

    for (vkey, border) in app
        .world_mut()
        .query::<(&VirtualKey, &BorderColor)>()
        .iter(app.world())
    {
        if vkey.key_code == KeyCode::KeyZ {
            assert_ne!(
                border.top,
                tonarack::ui::theme::Theme::ACCENT_PRIMARY,
                "KeyZ must NOT highlight VirtualKey while Add-Module ContextMenu is open"
            );
        }
    }
    assert_eq!(
        app.world()
            .resource::<Messages<ActionEvent>>()
            .iter_current_update_messages()
            .count(),
        0,
        "Spacebar while typing in Add-Module search must NOT trigger PlayPause"
    );

    // Close ContextMenu and play C-minor triad (KeyZ, KeyD, KeyB) -> verify VirtualKeyboard keys glow active!
    {
        let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        kb.release(KeyCode::KeyZ);
        kb.release(KeyCode::Space);
        kb.clear();
    }
    app.world_mut().resource_mut::<ContextMenuState>().is_open = false;
    app.update();

    {
        let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        kb.press(KeyCode::KeyZ);
        kb.press(KeyCode::KeyD);
        kb.press(KeyCode::KeyB);
    }
    app.update();

    let lit_chord_keys = app
        .world_mut()
        .query::<(&VirtualKey, &BorderColor)>()
        .iter(app.world())
        .filter(|(vk, b)| {
            matches!(vk.key_code, KeyCode::KeyZ | KeyCode::KeyD | KeyCode::KeyB)
                && b.top == tonarack::ui::theme::Theme::ACCENT_PRIMARY
        })
        .count();
    assert!(
        lit_chord_keys >= 3,
        "Expected all 3 chord keys (Z, D, B) on VirtualKeyboard to light up once modal closed, got {lit_chord_keys}"
    );
}

#[test]
fn library_browser_modal_scales_under_uiscale_toggles_cleanly_and_closes_on_escape() {
    let (mut app, _overlay_cam) = build_dogfood_eurorack_app();
    app.insert_resource(UiScale(0.4));
    app.update();

    // 1. Click PresetsMenuButton -> opens exactly 1 LibraryBrowserModal
    let presets_btn = app
        .world_mut()
        .query_filtered::<Entity, With<PresetsMenuButton>>()
        .single(app.world())
        .expect("PresetsMenuButton");
    press_vut_button(&mut app, presets_btn);

    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<LibraryBrowserModal>>()
            .iter(app.world())
            .count(),
        1
    );

    // Verify zoom-invariant scaling at UiScale(0.4) -> inv_scale == 2.5 (820 * 2.5 == 2050px, card title 15 * 2.5 == 37.5px)
    let win_node = app
        .world_mut()
        .query_filtered::<&Node, With<LibraryBrowserWindow>>()
        .single(app.world())
        .expect("LibraryBrowserWindow");
    assert_eq!(win_node.width, Val::Px(820.0 * 2.5));

    let title_font = app
        .world_mut()
        .query_filtered::<&TextFont, With<LibraryCardTitle>>()
        .iter(app.world())
        .next()
        .expect("LibraryCardTitle");
    assert_eq!(title_font.font_size, FontSize::Px(15.0 * 2.5));

    // 2. Clicking PresetsMenuButton again toggles it CLOSED instead of stacking a 2nd modal
    press_vut_button(&mut app, presets_btn);
    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<LibraryBrowserModal>>()
            .iter(app.world())
            .count(),
        0,
        "Second click on PresetsMenuButton must toggle LibraryBrowserModal closed"
    );

    // 3. Re-open modal, verify Key::Space appends ' ' in search bar AND CamelCase/spaced queries match,
    //    then verify first Escape clears query and second Escape closes modal.
    let overlay_cam = app
        .world_mut()
        .query_filtered::<Entity, With<OverlayCamera>>()
        .single(app.world())
        .expect("OverlayCamera");
    {
        let mut sys: SystemState<(Commands, Res<AssetServer>)> = SystemState::new(app.world_mut());
        let (mut commands, asset_server) = sys.get_mut(app.world_mut()).expect("sys");
        spawn_library_browser_modal(&mut commands, &asset_server, overlay_cam);
        sys.apply(app.world_mut());
    }
    app.update();

    {
        let mut q = app.world_mut().query_filtered::<
            &mut tonarack::ui::library_browser::LibrarySearchFocus,
            With<LibraryBrowserModal>,
        >();
        q.single_mut(app.world_mut()).unwrap().0 = true;
    }
    for (kc, lk) in [
        (KeyCode::KeyP, Key::Character("P".into())),
        (KeyCode::Space, Key::Space),
        (KeyCode::KeyS, Key::Character("S".into())),
    ] {
        app.world_mut().write_message(KeyboardInput {
            key_code: kc,
            logical_key: lk,
            state: ButtonState::Pressed,
            window: Entity::PLACEHOLDER,
            repeat: false,
            text: None,
        });
    }
    app.update();
    assert_eq!(
        app.world_mut()
            .query_filtered::<&LibrarySearchQuery, With<LibraryBrowserModal>>()
            .single(app.world())
            .unwrap()
            .0,
        "P S",
        "Key::Space in browser/winit must append a space to LibrarySearchQuery"
    );
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::Escape,
        logical_key: Key::Escape,
        state: ButtonState::Pressed,
        window: Entity::PLACEHOLDER,
        repeat: false,
        text: None,
    });
    app.update();
    assert_eq!(
        app.world_mut()
            .query_filtered::<&LibrarySearchQuery, With<LibraryBrowserModal>>()
            .single(app.world())
            .unwrap()
            .0,
        "",
        "First Escape with active search text must clear the search query"
    );

    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::Escape,
        logical_key: Key::Escape,
        state: ButtonState::Pressed,
        window: Entity::PLACEHOLDER,
        repeat: false,
        text: None,
    });
    app.update();
    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<LibraryBrowserModal>>()
            .iter(app.world())
            .count(),
        0,
        "Escape when search query is empty must dismiss LibraryBrowserModal"
    );
}

#[test]
fn polysynth_and_all_modules_showcase_separate_wide_synth_cards_and_resolve_all_44_queries() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    for preset in [Preset::PolysynthShowcase, Preset::AllModulesShowcase] {
        let mut state = preset.build_state(&registry);
        resolve_preset_node_overlaps(&mut state);

        let synth_width = tonarack::ui::library::estimated_node_dimensions("Poly Synth").0;
        let synth_x_right = state
            .nodes
            .values()
            .find(|n| matches!(n.state.module_name(), "Poly Synth" | "Synth"))
            .map(|n| n.position.x + synth_width)
            .expect("synth node must exist");
        let next_col_left = state
            .nodes
            .values()
            .filter(|n| {
                !matches!(
                    n.state.module_name(),
                    "Poly Synth" | "Synth" | "Universal Sequencer"
                )
            })
            .map(|n| n.position.x)
            .fold(f32::MAX, f32::min);
        assert!(
            next_col_left >= synth_x_right + 26.0,
            "{preset:?}: column after Synth/Poly Synth ({next_col_left}) must clear right edge ({synth_x_right}) by >= 26px"
        );
    }

    assert_eq!(Preset::ALL_PRESETS.len(), 44);
    for &p in Preset::ALL_PRESETS {
        assert_eq!(Preset::from_query(p.name()), Some(p));
        assert_eq!(Preset::from_query(&format!("{p:?}")), Some(p));
        let slug = p.name().to_ascii_lowercase().replace([' ', '/'], "_");
        assert_eq!(Preset::from_query(&slug), Some(p));
    }
}
