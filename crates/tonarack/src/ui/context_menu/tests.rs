#[cfg(test)]
mod context_menu_tests {
    use super::super::{spawn::*, state::*};

    #[test]
    fn test_extract_short_description() {
        assert_eq!(extract_short_description(""), "No description available.");
        assert_eq!(extract_short_description("# Title\nBody"), "Body");
        assert_eq!(extract_short_description("Simple text"), "Simple text");

        // Link Stripping
        assert_eq!(extract_short_description("[Link](http://url.com)"), "Link");
        assert_eq!(
            extract_short_description("Check [this](url) out"),
            "Check this out"
        );
        assert_eq!(
            extract_short_description("[One](u1) and [Two](u2)"),
            "One and Two"
        );

        // Edge cases
        assert_eq!(extract_short_description("[BrokenLink"), "[BrokenLink");
        assert_eq!(extract_short_description("No [url]here"), "No [url]here");

        assert_eq!(
            extract_short_description("Start [Link](url) End"),
            "Start Link End"
        );
    }

    #[test]
    fn test_menu_context_default() {
        let context = MenuContext::default();
        assert_eq!(context, MenuContext::Global);
    }

    // --- Additional tests ---

    #[test]
    fn test_extract_short_description_multiple_headers_skipped() {
        let md = "# Title\n## Subtitle\nActual body text";
        assert_eq!(extract_short_description(md), "Actual body text");
    }

    #[test]
    fn test_extract_short_description_only_headers() {
        let md = "# Title\n## Subtitle\n### Sub-sub";
        assert_eq!(extract_short_description(md), "No description available.");
    }

    #[test]
    fn test_extract_short_description_whitespace_lines_skipped() {
        let md = "   \n\n# Header\n  \nContent here";
        assert_eq!(extract_short_description(md), "Content here");
    }

    #[test]
    fn test_extract_short_description_nested_brackets() {
        let md = "Text with [[nested]] brackets";
        assert_eq!(
            extract_short_description(md),
            "Text with [[nested]] brackets"
        );
    }

    #[test]
    fn test_extract_short_description_strips_dangling_parens_and_conjunctions() {
        let comb = "Creates harmonic resonance and metallic coloration with spaced frequency notches (and, with feedback, sharp peaks) across the spectrum.";
        assert_eq!(
            extract_short_description(comb),
            "Creates harmonic resonance and metallic coloration with spaced frequency notches..."
        );

        let chord = "The Chordifier module converts single MIDI input notes into full chords based on a selectable scale and voicing.";
        assert_eq!(
            extract_short_description(chord),
            "The Chordifier module converts single MIDI input notes into full chords..."
        );
    }

    #[test]
    fn test_context_menu_state_default() {
        let state = ContextMenuState::default();
        assert!(!state.is_open);
        assert_eq!(state.position, bevy::math::Vec2::ZERO);
        assert_eq!(state.world_position, bevy::math::Vec2::ZERO);
        assert_eq!(state.context, MenuContext::Global);
        assert_eq!(state.search_query.len(), 0);
    }

    #[test]
    fn test_context_menu_state_mutation() {
        let state = ContextMenuState {
            is_open: true,
            search_query: "Delay".to_string(),
            position: bevy::math::Vec2::new(100.0, 200.0),
            context: MenuContext::Wire {
                entity: bevy::ecs::entity::Entity::PLACEHOLDER,
            },
            ..Default::default()
        };

        assert!(state.is_open);
        assert_eq!(state.search_query, "Delay");
        assert_eq!(state.position.x, 100.0);
        assert!(matches!(state.context, MenuContext::Wire { .. }));
    }

    #[test]
    fn test_menu_context_node_variant() {
        let ctx = MenuContext::Node {
            node_id: crate::audio::graph::NodeId(uuid::Uuid::nil()),
            entity: bevy::ecs::entity::Entity::PLACEHOLDER,
            name: "Oscillator".to_string(),
            description: "A test oscillator".to_string(),
        };
        assert_ne!(ctx, MenuContext::Global);
        if let MenuContext::Node { name, .. } = &ctx {
            assert_eq!(name, "Oscillator");
        } else {
            panic!("Expected MenuContext::Node");
        }
    }

    #[test]
    fn test_context_menu_action_spawn_node() {
        let action = ContextMenuAction::SpawnNode("Delay".to_string());
        let debug = format!("{action:?}");
        assert!(debug.contains("Delay"));
    }

    #[test]
    fn test_menu_context_parameter_variant() {
        let ctx = MenuContext::Parameter {
            node_id: crate::audio::graph::NodeId(uuid::Uuid::nil()),
            entity: bevy::ecs::entity::Entity::PLACEHOLDER,
            param_name: "gain".to_string(),
            label: "Gain".to_string(),
        };
        assert_ne!(ctx, MenuContext::Global);
        if let MenuContext::Parameter { param_name, .. } = &ctx {
            assert_eq!(param_name, "gain");
        } else {
            panic!("Expected MenuContext::Parameter");
        }
    }

    fn build_headless_interaction_app() -> (bevy::prelude::App, bevy::prelude::Entity) {
        use bevy::{
            prelude::*,
            time::TimeUpdateStrategy,
            window::{PrimaryWindow, WindowResolution},
        };

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::transform::TransformPlugin);
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<ButtonInput<MouseButton>>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<Touches>();
        app.add_message::<bevy::input::mouse::MouseMotion>();
        app.add_message::<bevy::input::mouse::MouseWheel>();
        app.add_message::<bevy::input::gestures::PinchGesture>();
        app.add_message::<bevy::input::mouse::MouseButtonInput>();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
        app.init_resource::<crate::audio::graph::AudioGraph>();
        app.init_resource::<crate::core::state::TonaRackState>();
        app.init_resource::<crate::ui::interaction::InteractionState>();
        app.init_resource::<ContextMenuState>();
        app.init_resource::<bevy::picking::hover::HoverMap>();
        app.add_systems(Update, crate::ui::interaction::handle_interactions);

        let window_entity = app
            .world_mut()
            .spawn((
                Window {
                    resolution: WindowResolution::new(1920, 1080),
                    ..default()
                },
                PrimaryWindow,
            ))
            .id();
        app.world_mut().spawn((
            Node::default(),
            crate::ui::editor::GraphEditorWorld,
            Transform::default(),
            GlobalTransform::default(),
        ));
        app.update();
        (app, window_entity)
    }

    #[test]
    fn test_single_slow_frame_click_does_not_open_context_menu() {
        use bevy::{
            input::{ButtonState, mouse::MouseButtonInput},
            prelude::*,
            time::TimeUpdateStrategy,
        };

        let (mut app, window_entity) = build_headless_interaction_app();

        // (a1) Clicking the bottom-right Minimap HUD region (1850, 990 on 1920x1080)
        // must NOT enter InteractionMode::Panning or open ContextMenu even with empty HoverMap.
        if let Some(mut win) = app.world_mut().get_mut::<Window>(window_entity) {
            win.set_cursor_position(Some(Vec2::new(1850.0, 990.0)));
        }
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Pressed,
            window: window_entity,
        });
        app.update();
        assert_eq!(
            app.world()
                .resource::<crate::ui::interaction::InteractionState>()
                .mode,
            crate::ui::interaction::InteractionMode::Idle,
            "Clicking bottom-right Minimap HUD region must not enter InteractionMode::Panning"
        );
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Released,
            window: window_entity,
        });
        app.update();
        assert!(!app.world().resource::<ContextMenuState>().is_open);

        // (a2) Single slow software-WebGL2 frame (dt = 650ms) on a normal short click at (600, 400)
        // where mouse_up arrives on the next frame must NOT open ContextMenu.
        if let Some(mut win) = app.world_mut().get_mut::<Window>(window_entity) {
            win.set_cursor_position(Some(Vec2::new(600.0, 400.0)));
        }
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Pressed,
            window: window_entity,
        });
        app.update();
        assert_eq!(
            app.world()
                .resource::<crate::ui::interaction::InteractionState>()
                .mode,
            crate::ui::interaction::InteractionMode::Panning
        );

        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(650),
        ));
        app.update();
        assert!(
            !app.world().resource::<ContextMenuState>().is_open,
            "Single slow post-press frame (650ms) must not falsely fire long-press"
        );

        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Released,
            window: window_entity,
        });
        app.update();
        assert!(
            !app.world().resource::<ContextMenuState>().is_open,
            "Releasing pointer after a slow frame must not open ContextMenu"
        );
    }

    #[test]
    fn test_pressed_button_blocks_pan_and_sustained_hold_opens_context_menu() {
        use bevy::{
            input::{ButtonState, mouse::MouseButtonInput},
            prelude::*,
            time::TimeUpdateStrategy,
        };
        use vut::Interaction;

        let (mut app, window_entity) = build_headless_interaction_app();
        if let Some(mut win) = app.world_mut().get_mut::<Window>(window_entity) {
            win.set_cursor_position(Some(Vec2::new(600.0, 400.0)));
        }

        let btn = app
            .world_mut()
            .spawn((vut::Button, Interaction::Pressed))
            .id();
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Pressed,
            window: window_entity,
        });
        app.update();
        assert_eq!(
            app.world()
                .resource::<crate::ui::interaction::InteractionState>()
                .mode,
            crate::ui::interaction::InteractionMode::Idle,
            "Pressed UI button must block background Panning"
        );
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Released,
            window: window_entity,
        });
        app.update();
        app.world_mut().entity_mut(btn).despawn();

        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(220),
        ));
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Pressed,
            window: window_entity,
        });
        app.update();
        for _ in 0..12 {
            app.update();
        }
        assert!(
            app.world().resource::<ContextMenuState>().is_open,
            "Genuine multi-frame stationary hold (> 0.55s) on empty canvas must open ContextMenu"
        );
    }

    #[test]
    fn test_context_menu_open_suppresses_virtual_key_physical_highlight() {
        use bevy::prelude::*;
        use vut::Interaction;

        use crate::ui::widgets::keyboard::{
            PIANO_WHITE_NOTE_BASE, VirtualKey, resting_key_colors, update_virtual_keyboard,
        };

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<ContextMenuState>();
        app.add_message::<bevy::input::keyboard::KeyboardInput>();
        app.add_systems(Update, update_virtual_keyboard);

        let vkey = VirtualKey {
            key_code: KeyCode::KeyZ,
            note_index: PIANO_WHITE_NOTE_BASE,
            color: Srgba::new(0.2, 0.8, 1.0, 1.0),
        };
        let (rest_bg, rest_border) = resting_key_colors(&vkey);
        let key_entity = app
            .world_mut()
            .spawn((
                vkey,
                BackgroundColor(rest_bg),
                BorderColor::from(rest_border),
                Interaction::None,
            ))
            .id();

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyZ);
        app.world_mut().resource_mut::<ContextMenuState>().is_open = true;
        app.update();

        assert_eq!(
            app.world().get::<BackgroundColor>(key_entity).unwrap().0,
            rest_bg,
            "KeyZ must NOT highlight VirtualKey while ContextMenuState::is_open is true"
        );

        app.world_mut().resource_mut::<ContextMenuState>().is_open = false;
        app.update();
        assert_eq!(
            app.world().get::<BackgroundColor>(key_entity).unwrap().0,
            Color::from(Srgba::new(0.2, 0.8, 1.0, 1.0)),
            "KeyZ must highlight VirtualKey once ContextMenuState::is_open is false"
        );
    }

    #[test]
    fn test_context_menu_z_index_above_virtual_keyboard_and_toggle_closes_menu() {
        use bevy::prelude::*;
        use vut::Interaction;

        use crate::ui::widgets::keyboard::{
            KEYBOARD_Z_INDEX, KeyboardToggleButton, VirtualKeyboardRoot, handle_keyboard_toggle,
            spawn_virtual_keyboard,
        };

        const {
            assert!(CONTEXT_MENU_BACKDROP_Z_INDEX > KEYBOARD_Z_INDEX);
            assert!(CONTEXT_MENU_DIALOG_Z_INDEX > CONTEXT_MENU_BACKDROP_Z_INDEX);
        }

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<Font>();
        app.init_resource::<crate::core::module::ModuleRegistry>();
        app.insert_resource(ContextMenuState {
            is_open: true,
            context: MenuContext::Global,
            ..Default::default()
        });
        app.world_mut()
            .spawn((Camera2d, crate::ui::editor::OverlayCamera));
        app.add_systems(
            Startup,
            (
                crate::ui::top_panel::setup_top_panel,
                spawn_virtual_keyboard,
            ),
        );
        app.add_systems(
            Update,
            (
                super::super::systems::update_context_menu_ui,
                handle_keyboard_toggle,
            ),
        );

        app.update();

        let kb_z = app
            .world_mut()
            .query_filtered::<&GlobalZIndex, With<VirtualKeyboardRoot>>()
            .single(app.world())
            .unwrap()
            .0;
        let backdrop_z = app
            .world_mut()
            .query_filtered::<&GlobalZIndex, With<ContextMenuBackdrop>>()
            .single(app.world())
            .unwrap()
            .0;
        let dialog_z = app
            .world_mut()
            .query_filtered::<&GlobalZIndex, With<ContextMenuDialog>>()
            .single(app.world())
            .unwrap()
            .0;

        assert!(backdrop_z > kb_z);
        assert!(dialog_z > backdrop_z);

        // Pressing TopPanel's single canonical KeyboardToggleButton must open VirtualKeyboardRoot
        // and close ContextMenuState.
        let toggle_ent = app
            .world_mut()
            .query_filtered::<Entity, With<KeyboardToggleButton>>()
            .single(app.world())
            .unwrap();

        *app.world_mut().get_mut::<Interaction>(toggle_ent).unwrap() = Interaction::Pressed;
        app.update();

        assert!(
            !app.world().resource::<ContextMenuState>().is_open,
            "Toggling VirtualKeyboardRoot open must close ContextMenuState"
        );
        let kb_vis = *app
            .world_mut()
            .query_filtered::<&Visibility, With<VirtualKeyboardRoot>>()
            .single(app.world())
            .unwrap();
        assert_eq!(kb_vis, Visibility::Visible);
    }

    #[test]
    fn test_contextual_menu_backdrop_is_pickable_and_z_ordered_above_hud() {
        use bevy::prelude::*;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .init_resource::<crate::core::module::ModuleRegistry>();

        let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
        app.world_mut().spawn(Window::default());

        app.add_systems(
            Update,
            move |mut commands: Commands,
                  registry: Res<crate::core::module::ModuleRegistry>,
                  asset_server: Res<AssetServer>,
                  window_query: Query<&Window>| {
                let font = asset_server.load(crate::ui::theme::Theme::font_main());
                spawn_context_menu(
                    &mut commands,
                    Vec2::new(120.0, 120.0),
                    &MenuContext::Wire {
                        entity: Entity::PLACEHOLDER,
                    },
                    "",
                    ContextMenuResources {
                        registry: &registry,
                        font: &font,
                        asset_server: &asset_server,
                        ui_scale: 1.0,
                        expanded_size: false,
                        category_filter: ModuleCategoryFilter::All,
                        selected_index: 0,
                        node_is_bypassed: false,
                        node_is_collapsed: false,
                    },
                    overlay_cam,
                    &window_query,
                );
            },
        );

        app.update();

        let mut backdrop_q = app.world_mut().query_filtered::<(
            Option<&Pickable>,
            Option<&bevy::ui::FocusPolicy>,
            &GlobalZIndex,
        ), With<ContextMenuBackdrop>>();
        let (pickable, focus_policy, backdrop_z) = {
            let backdrops: Vec<_> = backdrop_q.iter(app.world()).collect();
            assert_eq!(backdrops.len(), 1, "Expected one ContextMenuBackdrop");
            (
                backdrops[0].0.copied(),
                backdrops[0].1.copied(),
                backdrops[0].2.0,
            )
        };
        assert!(
            pickable.is_none_or(|p| p.should_block_lower && p.is_hoverable),
            "ContextMenuBackdrop must not carry Pickable::IGNORE"
        );
        assert!(
            !matches!(focus_policy, Some(bevy::ui::FocusPolicy::Pass)),
            "ContextMenuBackdrop must not carry FocusPolicy::Pass"
        );
        assert_eq!(backdrop_z, CONTEXT_MENU_BACKDROP_Z);
        assert!(
            backdrop_z > 200,
            "ContextMenuBackdrop Z ({}) must sit above TopPanel (200) and VirtualKeyboard (130)",
            backdrop_z
        );

        let mut dialog_q = app
            .world_mut()
            .query_filtered::<&GlobalZIndex, With<ContextMenuDialog>>();
        let dialogs: Vec<_> = dialog_q.iter(app.world()).collect();
        assert_eq!(dialogs.len(), 1, "Expected one ContextMenuDialog");
        assert_eq!(dialogs[0].0, CONTEXT_MENU_DIALOG_Z);
        assert!(
            dialogs[0].0 > backdrop_z,
            "ContextMenuDialog Z ({}) must sit above ContextMenuBackdrop Z ({})",
            dialogs[0].0,
            backdrop_z
        );
    }

    #[test]
    fn test_global_menu_z_indices_sit_above_hud() {
        use bevy::prelude::*;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .init_resource::<crate::core::module::ModuleRegistry>();

        let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
        app.world_mut().spawn(Window::default());

        app.add_systems(
            Update,
            move |mut commands: Commands,
                  registry: Res<crate::core::module::ModuleRegistry>,
                  asset_server: Res<AssetServer>,
                  window_query: Query<&Window>| {
                let font = asset_server.load(crate::ui::theme::Theme::font_main());
                spawn_context_menu(
                    &mut commands,
                    Vec2::new(200.0, 200.0),
                    &MenuContext::Global,
                    "",
                    ContextMenuResources {
                        registry: &registry,
                        font: &font,
                        asset_server: &asset_server,
                        ui_scale: 1.0,
                        expanded_size: false,
                        category_filter: ModuleCategoryFilter::All,
                        selected_index: 0,
                        node_is_bypassed: false,
                        node_is_collapsed: false,
                    },
                    overlay_cam,
                    &window_query,
                );
            },
        );

        app.update();

        let backdrop_z = app
            .world_mut()
            .query_filtered::<&GlobalZIndex, With<ContextMenuBackdrop>>()
            .single(app.world())
            .expect("ContextMenuBackdrop should exist")
            .0;
        let dialog_z = app
            .world_mut()
            .query_filtered::<&GlobalZIndex, With<ContextMenuDialog>>()
            .single(app.world())
            .expect("ContextMenuDialog should exist")
            .0;
        assert_eq!(backdrop_z, CONTEXT_MENU_BACKDROP_Z);
        assert_eq!(dialog_z, CONTEXT_MENU_DIALOG_Z);
        assert!(backdrop_z > 200 && dialog_z > backdrop_z);
    }

    #[test]
    fn test_backdrop_click_closes_context_menu() {
        use bevy::prelude::*;
        use vut::Interaction;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<bevy::input::keyboard::KeyboardInput>()
            .insert_resource(ContextMenuState {
                is_open: true,
                ..Default::default()
            })
            .add_systems(Update, super::super::systems::handle_context_menu_input);

        app.world_mut()
            .spawn((ContextMenuBackdrop, Interaction::Pressed));
        app.world_mut()
            .spawn((ContextMenuDialog, Interaction::None));

        app.update();

        assert!(
            !app.world().resource::<ContextMenuState>().is_open,
            "Clicking ContextMenuBackdrop outside ContextMenuDialog must dismiss the menu"
        );
    }

    #[test]
    fn test_extract_short_description_strips_internal_struct_names_keeping_acronyms() {
        let cleaned = extract_short_description(
            "# Additive\nHarmonic oscillator (AdditiveNode) with (LFO) and (FM) routing.",
        );
        assert!(
            !cleaned.contains("AdditiveNode"),
            "Internal Rust struct name must be stripped: {cleaned}"
        );
        assert!(
            cleaned.contains("(LFO)") && cleaned.contains("(FM)"),
            "User-facing audio acronyms must be preserved: {cleaned}"
        );
    }

    #[test]
    fn test_module_picker_arrow_navigation_and_category_filter_match_grid_order() {
        use bevy::prelude::*;

        let mut reg = crate::core::module::ModuleRegistry::default();
        crate::register_default_modules(&mut reg);

        let filter_count = {
            let all_filters = visible_grid_modules(&reg, "", ModuleCategoryFilter::Filter);
            assert!(
                !all_filters.is_empty(),
                "Filter category must contain at least one registered module"
            );
            assert!(
                all_filters.windows(2).all(|w| w[0] <= w[1]),
                "visible_grid_modules must stay sorted in visual grid order"
            );
            all_filters.len()
        };

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(reg)
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<bevy::input::keyboard::KeyboardInput>()
            .insert_resource(ContextMenuState {
                is_open: true,
                category_filter: ModuleCategoryFilter::Filter,
                ..Default::default()
            })
            .add_systems(Update, super::super::systems::handle_context_menu_input);

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::ArrowRight);
        app.update();

        let expected = usize::from(filter_count > 1);
        assert_eq!(
            app.world().resource::<ContextMenuState>().selected_index,
            expected,
            "ArrowRight must advance selected_index in visual grid order"
        );
    }
}
