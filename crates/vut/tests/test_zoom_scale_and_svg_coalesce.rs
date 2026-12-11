//! End-to-end verification of `ZoomableView` focal-point zoom, `UiScale` + `UiTransform` touch
//! hitbox & drag accuracy, `CachedLogicalBounds` transform scaling, trackpad `PinchGesture` /
//! `MouseScrollUnit::Pixel` normalization, and continuous-zoom `SvgSurface` raster coalescing.

use bevy::{
    input::{
        gestures::PinchGesture,
        mouse::{MouseScrollUnit, MouseWheel},
        touch::{TouchInput, TouchPhase},
    },
    math::Affine2,
    prelude::*,
    ui::{ComputedNode, UiGlobalTransform},
};
use vut::{
    A11yNode, CachedLogicalBounds, Fader, FaderState, Interaction, Slider, SliderState,
    TouchGestureArena, VutEnvironment, Widget,
    widgets::{
        slider::{SliderTrack, handle_slider_touch_capture},
        zoomable_view::{ZoomContentFrame, ZoomState, ZoomableView, update_zoomable_physics},
    },
};
use vut_core::PointerIdKey;

#[test]
fn zoomable_view_pinch_locks_focal_point_and_updates_a11y_without_triple_pan() {
    let mut app = App::new();
    app.add_plugins(vut::VutBoundsPlugin)
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<Touches>()
        .init_resource::<TouchGestureArena>()
        .init_resource::<UiScale>()
        .add_message::<TouchInput>()
        .add_message::<MouseWheel>()
        .add_message::<PinchGesture>()
        .add_systems(PreUpdate, bevy::input::touch::touch_screen_input_system)
        .add_systems(Update, update_zoomable_physics);

    let env = VutEnvironment::default();
    let root = app.world_mut().spawn(Node::default()).id();
    let mut zoom_ent = Entity::PLACEHOLDER;
    app.world_mut().commands().entity(root).with_children(|p| {
        zoom_ent = ZoomableView::new().spawn(p, &env);
    });
    app.world_mut().flush();

    let children: Vec<Entity> = app
        .world()
        .get::<Children>(zoom_ent)
        .expect("zoom children")
        .iter()
        .collect();
    assert_eq!(children.len(), 1);
    let content_ent = children[0];
    assert!(app.world().get::<ZoomContentFrame>(content_ent).is_some());

    // Simulate laid-out container (800x600 centered at 400,300) and content pivot C_0 = (200, 150).
    app.world_mut().entity_mut(zoom_ent).insert((
        ComputedNode {
            size: Vec2::new(800.0, 600.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        UiGlobalTransform::from(Affine2::from_translation(Vec2::new(400.0, 300.0))),
    ));
    app.world_mut().entity_mut(content_ent).insert((
        ComputedNode {
            size: Vec2::new(400.0, 300.0),
            inverse_scale_factor: 1.0,
            ..default()
        },
        UiGlobalTransform::from(Affine2::from_translation(Vec2::new(200.0, 150.0))),
    ));

    // Start 2-finger pinch centered at focal F = (600, 400), distance = 100 px.
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(550.0, 400.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 10,
    });
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(650.0, 400.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 11,
    });
    app.update();

    // Spread fingers to 200 px around the exact same midpoint (600, 400) -> 2.0x zoom.
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Moved,
        position: Vec2::new(500.0, 400.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 10,
    });
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Moved,
        position: Vec2::new(700.0, 400.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 11,
    });
    app.update();

    let st = app.world().get::<ZoomState>(zoom_ent).expect("ZoomState");
    assert!(
        (st.scale - 2.0).abs() < 1e-4,
        "expected 2.0x scale, got {}",
        st.scale
    );

    // Content local point originally under F=(600,400) was p_local = F - C_0 = (400, 250).
    // After 2.0x zoom, C_0 + st.offset + 2.0 * p_local MUST still equal (600, 400)!
    let c0 = Vec2::new(200.0, 150.0);
    let p_local = Vec2::new(600.0, 400.0) - c0;
    let screen_after = c0 + st.offset + st.scale * p_local;
    assert!(
        (screen_after - Vec2::new(600.0, 400.0)).length() < 1e-2,
        "focal point under pinch drifted from (600,400) to {screen_after:?} (offset={:?})",
        st.offset
    );

    let a11y = app.world().get::<A11yNode>(zoom_ent).expect("A11yNode");
    assert_eq!(a11y.value.as_deref(), Some("200%"));

    // Verify `ZoomContentFrame`'s `UiTransform` actually received both `scale` and `translation`!
    let ui_tf = app
        .world()
        .get::<UiTransform>(content_ent)
        .expect("ZoomContentFrame UiTransform");
    assert_eq!(ui_tf.scale, Vec2::splat(2.0));
    assert_eq!(ui_tf.translation, Val2::px(st.offset.x, st.offset.y));
}

#[test]
fn zoomable_view_pixel_wheel_and_trackpad_pinch_gesture_normalize_cleanly() {
    let mut app = App::new();
    app.add_plugins(vut::VutBoundsPlugin)
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<UiScale>()
        .add_message::<MouseWheel>()
        .add_message::<PinchGesture>()
        .add_systems(Update, update_zoomable_physics);

    let env = VutEnvironment::default();
    let root = app.world_mut().spawn(Node::default()).id();
    let mut zoom_ent = Entity::PLACEHOLDER;
    app.world_mut().commands().entity(root).with_children(|p| {
        zoom_ent = ZoomableView::new().spawn(p, &env);
    });
    app.world_mut().flush();
    *app.world_mut().get_mut::<Interaction>(zoom_ent).unwrap() = Interaction::Hovered;

    // 1. Trackpad `PinchGesture(0.25)` zooms smoothly to 1.25x (125%).
    app.world_mut().write_message(PinchGesture(0.25));
    app.update();
    let s1 = app.world().get::<ZoomState>(zoom_ent).unwrap().scale;
    assert!((s1 - 1.25).abs() < 1e-4, "expected 1.25x, got {s1}");
    assert_eq!(
        app.world()
            .get::<A11yNode>(zoom_ent)
            .unwrap()
            .value
            .as_deref(),
        Some("125%")
    );

    // 2. Trackpad `MouseScrollUnit::Pixel` with Ctrl held (32 px = 1 line = +10% multiplier, not +320%!).
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::ControlLeft);
    app.world_mut().write_message(MouseWheel {
        unit: MouseScrollUnit::Pixel,
        x: 0.0,
        y: 32.0,
        window: Entity::PLACEHOLDER,
        phase: TouchPhase::Moved,
    });
    app.update();
    let s2 = app.world().get::<ZoomState>(zoom_ent).unwrap().scale;
    assert!(
        (s2 - 1.25 * 1.10).abs() < 1e-3,
        "expected smooth 1.375x pixel-wheel zoom, got {s2}"
    );
}

#[test]
fn slider_fader_and_cached_bounds_stay_1_to_1_under_ui_scale_and_zoom_transform() {
    // 1. CachedLogicalBounds reflects `UiGlobalTransform` 2.5x zoom scale accurately.
    let cn = ComputedNode {
        size: Vec2::new(200.0, 40.0),
        inverse_scale_factor: 0.5, // e.g. 2x HiDPI -> 100x20 base logical size
        ..default()
    };
    let gt = UiGlobalTransform::from(Affine2::from_scale_angle_translation(
        Vec2::splat(2.5),
        0.0,
        Vec2::new(600.0, 400.0),
    ));
    let bounds = CachedLogicalBounds::from_layout(&cn, Some(&gt), None);
    assert!(bounds.valid);
    assert_eq!(bounds.center, Vec2::new(300.0, 200.0));
    assert_eq!(bounds.size, Vec2::new(250.0, 50.0));

    // 2. Touching a Slider under BOTH `UiScale(2.0)` AND `ZoomableView` `2.0x` scale maps 1:1 on screen.
    let mut app = App::new();
    app.add_plugins(vut::VutBoundsPlugin)
        .init_resource::<Time>()
        .init_resource::<TouchGestureArena>()
        .insert_resource(UiScale(2.0))
        .add_message::<TouchInput>()
        .add_systems(
            Update,
            (
                handle_slider_touch_capture,
                vut::widgets::fader::handle_fader_and_encoder_touch_capture,
            ),
        );

    let env = VutEnvironment::default();
    let root = app.world_mut().spawn(Node::default()).id();
    let mut slider_ent = Entity::PLACEHOLDER;
    let mut fader_ent = Entity::PLACEHOLDER;
    app.world_mut().commands().entity(root).with_children(|p| {
        slider_ent = Slider::new("Gain").min(0.0).max(100.0).spawn(p, &env);
        fader_ent = Fader::new("Volume").min(0.0).max(100.0).spawn(p, &env);
    });
    app.world_mut().flush();

    // Base slider track is 100 dp wide; at `window_dpi = 1.0`, `UiScale = 2.0`, `inverse_scale_factor = 0.5`,
    // `ComputedNode.size = (200, 24)` physical px. Inside a `2.0x` `ZoomableView`, its actual on-screen
    // window-logical width is `100 * 2.0 (UiScale) * 2.0 (Zoom) = 400` window px!
    // Place center at physical `(500, 200)` -> UI-logical `(250, 100)` -> window-logical `(500, 200)`,
    // spanning `x = 300..700` in window-logical pixels.
    let track_ent = app
        .world_mut()
        .query_filtered::<Entity, With<SliderTrack>>()
        .single(app.world())
        .expect("SliderTrack");
    app.world_mut().entity_mut(track_ent).insert((
        ComputedNode {
            size: Vec2::new(200.0, 24.0),
            inverse_scale_factor: 0.5,
            ..default()
        },
        UiGlobalTransform::from(Affine2::from_scale_angle_translation(
            Vec2::splat(2.0),
            0.0,
            Vec2::new(500.0, 200.0),
        )),
    ));

    // Tap at 75% across the zoomed window-logical track (`x = 300 + 0.75 * 400 = 600`, `y = 200`).
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(600.0, 200.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 1,
    });
    app.update();
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Ended,
        position: Vec2::new(600.0, 200.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 1,
    });
    app.update();

    let slider_val = app.world().get::<SliderState>(slider_ent).unwrap().current;
    assert!(
        (slider_val - 75.0).abs() < 0.5,
        "expected zoomed slider tap at x=600 (75% of 300..700) to yield 75.0, got {slider_val}"
    );

    // Fader: base 100 dp tall, `UiScale(2.0)` + `2.0x` `ZoomableView` -> 400 window-px tall on glass,
    // centered at `(900, 400)` (`y = 200..600`). Dragging upward by `100` window-px = +25.0!
    app.world_mut().entity_mut(fader_ent).insert((
        ComputedNode {
            size: Vec2::new(40.0, 200.0),
            inverse_scale_factor: 0.5,
            ..default()
        },
        UiGlobalTransform::from(Affine2::from_scale_angle_translation(
            Vec2::splat(2.0),
            0.0,
            Vec2::new(900.0, 400.0),
        )),
    ));
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Started,
        position: Vec2::new(900.0, 500.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 2,
    });
    app.update();
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Moved,
        position: Vec2::new(900.0, 400.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 2,
    });
    app.update();
    app.world_mut().write_message(TouchInput {
        phase: TouchPhase::Ended,
        position: Vec2::new(900.0, 400.0),
        window: Entity::PLACEHOLDER,
        force: None,
        id: 2,
    });
    app.update();

    let fader_val = app.world().get::<FaderState>(fader_ent).unwrap().current;
    assert!(
        (fader_val - 25.0).abs() < 0.5,
        "expected 100 window-px drag across 400 window-px zoomed fader to yield +25.0, got {fader_val}"
    );
    assert!(
        app.world()
            .resource::<TouchGestureArena>()
            .owner_of(PointerIdKey(2))
            .is_some()
    );
}

#[cfg(feature = "svg")]
#[test]
fn svg_surfaces_coalesce_rasterization_during_continuous_uiscale_zoom_and_crisp_settle() {
    use vut::{
        ActiveTheme, MotionSettings, SvgIcon, SvgRasterCache, TextDirectionRes, VutVectorPlugin,
        vector::SvgZoomSettleState, vector_icons,
    };
    use vut_core::{TextDirection, tokens::presets::editorial_light};

    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<UiScale>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<vut::SvgAsset>>()
        .insert_resource(ActiveTheme::new(editorial_light()))
        .insert_resource(MotionSettings::default())
        .insert_resource(TextDirectionRes(TextDirection::Ltr))
        .add_message::<AssetEvent<vut::SvgAsset>>()
        .add_plugins(VutVectorPlugin);

    let env = VutEnvironment::default();
    let root = app.world_mut().spawn(Node::default()).id();
    let mut icons = Vec::new();
    app.world_mut().commands().entity(root).with_children(|p| {
        for _ in 0..12 {
            icons.push(SvgIcon::new(vector_icons::COMPASS, 24.0).spawn(p, &env));
        }
    });
    app.world_mut().flush();
    for &e in &icons {
        let mut cn = app.world_mut().get_mut::<ComputedNode>(e).unwrap();
        cn.size = Vec2::splat(24.0);
        cn.inverse_scale_factor = 1.0;
    }
    app.update();
    assert_eq!(
        app.world()
            .resource::<SvgRasterCache>()
            .total_rasterizations(),
        1
    );

    // Simulate a smooth 20-frame continuous `UiScale` zoom from `1.0` -> `1.60` (`24 px` -> `38 px`).
    for step in 1..=20 {
        let scale = 1.0 + (step as f32) * 0.03;
        app.world_mut().resource_mut::<UiScale>().0 = scale;
        let phys = (24.0 * scale).round();
        for &e in &icons {
            let mut cn = app.world_mut().get_mut::<ComputedNode>(e).unwrap();
            cn.size = Vec2::splat(phys);
            cn.inverse_scale_factor = 1.0 / scale;
        }
        app.update();
    }

    let during_zoom = app
        .world()
        .resource::<SvgRasterCache>()
        .total_rasterizations();
    assert!(
        during_zoom <= 2,
        "20-frame smooth UiScale zoom within 1.6x must coalesce intermediate frames (got {during_zoom} rasterizations)"
    );
    assert!(
        app.world().resource::<SvgZoomSettleState>().is_settling(),
        "SvgZoomSettleState must keep throttler awake until final crisp settle frame"
    );

    // Hold `UiScale` steady for 2 settle frames -> exact 38x38 crisp rasterization runs once, then parks!
    app.update();
    app.update();
    assert!(
        !app.world().resource::<SvgZoomSettleState>().is_settling(),
        "SvgZoomSettleState must park at 0 Hz after crisp settle"
    );
    let settled_count = app
        .world()
        .resource::<SvgRasterCache>()
        .total_rasterizations();
    assert_eq!(
        settled_count,
        during_zoom + 1,
        "expected exactly 1 final crisp rasterization on zoom settle"
    );
    let h = app
        .world()
        .get::<ImageNode>(icons[0])
        .unwrap()
        .image
        .clone();
    let img = app.world().resource::<Assets<Image>>().get(&h).unwrap();
    assert_eq!(img.texture_descriptor.size.width, 38);
    assert_eq!(img.texture_descriptor.size.height, 38);
}
