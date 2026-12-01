//! End-to-end verification suite for VUT's zero-audio game UI profile (`VutGamePlugin`,
//! `OverlayCameraTarget`, viewport-clamped portals, `MoodThemeBlend`, scoped spatial/gamepad
//! focus, borderless `Slider`, multi-page `RadialMenu`, `FilterBar`, and `TextInput` guard).

use bevy::prelude::*;
use vut::{
    ActiveFocusScope, Column, FilterBar, FilterBarState, FilterItem, FocusActivate,
    FocusBumperStep, FocusManager, FocusScope, HasModifier, Label, MachinedButton,
    MachinedButtonState, Modal, MoodThemeBlend, OverlayCameraTarget, OverlayRoot,
    OverlayViewportBounds, PortalAnchor, PortalBuilder, RadialGeometry, RadialItem, RadialMenu,
    RadialMenuSelect, RadialMenuState, RadialPage, Slider, SliderState, TextInput, TextInputState,
    ThemeTokens, Tooltip, VutEnvironment, VutGamePlugin, Widget, is_any_text_input_focused,
    tabular_font_features,
};

fn build_headless_game_app() -> App {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<Touches>()
        .init_resource::<Assets<Image>>()
        .insert_resource(ThemeTokens::coastal_golden_hour())
        .add_plugins(VutGamePlugin);
    app
}

#[test]
fn game_plugin_omits_global_3d_transforms_and_propagates_overlay_camera_target() {
    let mut app = build_headless_game_app();
    let hud_camera = app
        .world_mut()
        .spawn(Name::new("HudRenderTargetCamera"))
        .id();
    app.insert_resource(OverlayCameraTarget(Some(hud_camera)));
    app.insert_resource(OverlayViewportBounds(Some(Vec2::new(390.0, 844.0))));

    // Plain UI nodes spawned under VutGamePlugin must NOT be bloated with 3D GlobalTransform.
    let plain_hud_node = app.world_mut().spawn(Node::default()).id();
    app.update();
    assert!(
        app.world().get::<GlobalTransform>(plain_hud_node).is_none(),
        "VutGamePlugin must not attach 3D GlobalTransform to every UI Node"
    );

    // OverlayRoot must inherit UiTargetCamera(hud_camera) for offscreen / 3D-phone UI rendering.
    let overlay_root = app
        .world_mut()
        .query_filtered::<Entity, With<OverlayRoot>>()
        .single(app.world())
        .expect("OverlayRoot spawned");
    let attached_cam = app
        .world()
        .get::<bevy::ui::UiTargetCamera>(overlay_root)
        .expect("OverlayRoot must carry UiTargetCamera");
    assert_eq!(attached_cam.0, hud_camera);

    // Switching OverlayCameraTarget to None cleanly removes UiTargetCamera without panic.
    app.world_mut().resource_mut::<OverlayCameraTarget>().0 = None;
    app.update();
    assert!(
        app.world()
            .get::<bevy::ui::UiTargetCamera>(overlay_root)
            .is_none()
    );
}

#[test]
fn portal_clamps_inside_mobile_portrait_390x844_viewport() {
    let mut app = build_headless_game_app();
    app.insert_resource(OverlayViewportBounds(Some(Vec2::new(390.0, 844.0))));

    let mut portal_entity = Entity::PLACEHOLDER;
    let mut anchor_entity = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|parent| {
            let spawned = PortalBuilder::new("MobileDropdown")
                .anchor(PortalAnchor::FollowParent { offset: Vec2::ZERO })
                .portal_node(Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(180.0),
                    height: Val::Px(120.0),
                    ..default()
                })
                .spawn(parent);
            anchor_entity = spawned.anchor;
            portal_entity = spawned.portal;
        });
    app.world_mut().flush();

    // Place anchor near bottom-right corner of 390x844 portrait screen.
    let mut anchor_comp = ComputedNode::default();
    anchor_comp.size = Vec2::new(80.0, 32.0);
    anchor_comp.inverse_scale_factor = 1.0;
    app.world_mut().entity_mut(anchor_entity).insert((
        anchor_comp,
        bevy::ui::UiGlobalTransform::from_xy(350.0, 810.0),
    ));

    let mut portal_comp = ComputedNode::default();
    portal_comp.size = Vec2::new(180.0, 120.0);
    portal_comp.inverse_scale_factor = 1.0;
    app.world_mut()
        .entity_mut(portal_entity)
        .insert(portal_comp);

    app.update();

    let node = app.world().get::<Node>(portal_entity).expect("portal node");
    match (node.left, node.top) {
        (Val::Px(left), Val::Px(top)) => {
            assert!(
                left + 180.0 <= 390.0,
                "portal overflowed 390px mobile width: left={left}"
            );
            assert!(
                top + 120.0 <= 844.0,
                "portal overflowed 844px mobile height: top={top}"
            );
        }
        other => panic!("expected clamped Val::Px coordinates, got {other:?}"),
    }
}

#[test]
fn mood_theme_blend_transitions_day_golden_night_borderlessly_with_zero_idle_churn() {
    let mut app = build_headless_game_app();
    let mut mood = MoodThemeBlend::coastal();
    mood.enabled = true;
    mood.set_from_diurnal_clock(12.0, 0.0); // Bright midday
    app.insert_resource(mood);

    app.update();
    let noon = app.world().resource::<ThemeTokens>().clone();
    assert!(noon.is_borderless());
    assert_eq!(noon.border_rect(), UiRect::ZERO);
    assert!(
        noon.surface.to_srgba().red > 0.75,
        "midday coastal surface should be warm alabaster"
    );

    // Static clock produces zero ThemeTokens change ticks.
    app.world_mut().clear_trackers();
    app.update();
    assert!(!app.world().is_resource_changed::<ThemeTokens>());

    // Night transition shifts cleanly to deep smoked coastal glass while remaining borderless.
    app.world_mut()
        .resource_mut::<MoodThemeBlend>()
        .set_from_diurnal_clock(23.0, 0.0);
    app.update();
    let night = app.world().resource::<ThemeTokens>().clone();
    assert!(night.is_borderless());
    assert!(night.surface.to_srgba().red < 0.12);
    assert!(night.surface.to_srgba().blue > night.surface.to_srgba().red);
}

#[test]
fn complete_game_overlay_workflow_atlas_filter_casting_slider_weapon_wheel_and_ime_guard() {
    let mut app = build_headless_game_app();
    let env = VutEnvironment::new().set(ThemeTokens::coastal_golden_hour());

    // Ensure tabular font feature builder succeeds cleanly.
    let _tnum = tabular_font_features();

    let filter_sig = app.world_mut().spawn(vut::Signal::new(0_usize)).id();
    let slider_sig = app.world_mut().spawn(vut::Signal::new(0.0_f32)).id();
    let btn_sig = app.world_mut().spawn(vut::Signal::new(false)).id();
    let wheel_sig = app.world_mut().spawn(vut::Signal::new(String::new())).id();

    let mut filter_id = Entity::PLACEHOLDER;
    let mut slider_id = Entity::PLACEHOLDER;
    let mut btn_id = Entity::PLACEHOLDER;
    let mut input_id = Entity::PLACEHOLDER;
    let mut wheel_id = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            // Scope 1: World Map Atlas filter bar
            filter_id = FilterBar::new(vec![
                FilterItem::with_count("ALL", 48),
                FilterItem::with_count("QUESTS", 11),
                FilterItem::with_count("SAFEHOUSES", 6),
                FilterItem::with_count("SHOPS", 9),
            ])
            .bind(filter_sig)
            .focus_scope(1)
            .spawn(root, &env);

            // Scope 2: Casting Studio controls (bipolar RBF slider + CTA + BYOK TextInput + borderless Modal)
            slider_id = Slider::bipolar("Nose Bridge")
                .with_label(true)
                .with_value_readout(true)
                .bind(slider_sig)
                .focus_scope(2)
                .spawn(root, &env);

            btn_id = MachinedButton::new("Play As Character")
                .bind(btn_sig)
                .no_border()
                .focus_scope(2)
                .spawn(root, &env);

            input_id = TextInput::new()
                .placeholder("Enter Gemini API key")
                .focus_scope(2)
                .spawn(root, &env);

            let _tip = Tooltip::new(Label::new("Hint"), "Scoped tooltip").spawn(root, &env);
            let _modal = Modal::new()
                .show(false)
                .children(Column::new().children((Label::new("Borderless Coastal Modal"),)))
                .spawn(root, &env);

            // Multi-page Weapons/Items radial wheel
            wheel_id = RadialMenu::new(vec![
                RadialPage::new(
                    "WEAPONS",
                    vec![
                        RadialItem::new("compact_pistol", "SIDEARM").meta("15 / 120"),
                        RadialItem::new("marina_carbine", "MARINA CARBINE").meta("30 / 180"),
                    ],
                ),
                RadialPage::new(
                    "ITEMS",
                    vec![RadialItem::new("recon_binos", "2.4X BINOS").meta("TAG")],
                ),
            ])
            .bind(wheel_sig)
            .spawn(root, &env);
        });
    app.world_mut().flush();

    // Activate Scope 1 (Atlas): RB bumper advances Atlas filter without touching Scope 2.
    app.insert_resource(ActiveFocusScope(Some(1)));
    app.update();
    app.world_mut().write_message(FocusBumperStep { delta: 1 });
    app.update();
    assert_eq!(
        app.world()
            .get::<FilterBarState>(filter_id)
            .expect("filter state")
            .active_index,
        1
    );

    // Switch to Scope 2 (Casting Studio): FocusActivate toggles button; TextInput focus guard flips true.
    app.world_mut().resource_mut::<ActiveFocusScope>().0 = Some(2);
    app.world_mut()
        .entity_mut(btn_id)
        .trigger(|target| FocusActivate { target });
    app.update();
    assert!(
        app.world()
            .get::<MachinedButtonState>(btn_id)
            .expect("button state")
            .is_on
    );

    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(input_id);
    let focused_on_input = bevy::ecs::system::RunSystemOnce::run_system_once(
        app.world_mut(),
        |fm: Option<Res<FocusManager>>, inputs: Query<(), With<TextInputState>>| {
            is_any_text_input_focused(fm.as_deref(), &inputs)
        },
    )
    .expect("system runs");
    assert!(focused_on_input);

    // Focus slider: TextInput focus guard returns false so normal modal bindings work.
    app.world_mut()
        .resource_mut::<FocusManager>()
        .focused_entity = Some(slider_id);
    let focused_after = bevy::ecs::system::RunSystemOnce::run_system_once(
        app.world_mut(),
        |fm: Option<Res<FocusManager>>, inputs: Query<(), With<TextInputState>>| {
            is_any_text_input_focused(fm.as_deref(), &inputs)
        },
    )
    .expect("system runs");
    assert!(!focused_after);
    assert_eq!(
        app.world()
            .get::<SliderState>(slider_id)
            .expect("slider")
            .format_value(),
        "+0.00"
    );

    // Open RadialMenu on compact 844x390 mobile landscape, highlight slot 1, and confirm.
    let mut select_reader = app
        .world_mut()
        .resource_mut::<Messages<RadialMenuSelect>>()
        .get_cursor();
    {
        let mut st = app
            .world_mut()
            .get_mut::<RadialMenuState>(wheel_id)
            .expect("wheel state");
        st.viewport_size = Vec2::new(844.0, 390.0);
        assert!(RadialGeometry::for_viewport(844.0, 390.0).outer_span_px() <= 358.0);
        st.open_page(0);
        assert_eq!(st.update_vector(Vec2::new(0.0, -0.9)), Some(1));
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();

    let messages = app.world().resource::<Messages<RadialMenuSelect>>();
    let picked: Vec<_> = select_reader.read(messages).collect();
    assert_eq!(picked.len(), 1);
    assert_eq!(picked[0].item_id, "marina_carbine");
    assert!(
        !app.world()
            .get::<RadialMenuState>(wheel_id)
            .expect("wheel")
            .open
    );
    assert_eq!(
        app.world().get::<FocusScope>(filter_id).copied(),
        Some(FocusScope(1))
    );
}
