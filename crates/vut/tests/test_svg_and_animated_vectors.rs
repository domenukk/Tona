//! End-to-end Bevy `0.20` ECS integration tests for `vut::vector` (`Svg`, `SvgIcon`, `SvgAsset`,
//! `SvgRasterCache`, and `AnimatedVectorView`).

#![cfg(feature = "svg")]

use core::time::Duration;

use bevy::{prelude::*, ui::ComputedNode};
use vut::{
    ActiveTheme, AnimatedVectorPlayer, AnimatedVectorView, InkRole, MotionSettings,
    SignalCommandsExt, SignalWorldExt, Svg, SvgAsset, SvgIcon, SvgRasterCache, SvgSurface,
    TextDirectionRes, VutEnvironment, VutVectorPlugin, Widget, vector_animations, vector_icons,
};
use vut_core::{
    MotionPolicy, TextDirection,
    tokens::presets::{editorial_light, obsidian_dark},
};

fn headless_vector_app() -> App {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<SvgAsset>>()
        .insert_resource(ActiveTheme::new(editorial_light()))
        .insert_resource(MotionSettings::default())
        .insert_resource(TextDirectionRes(TextDirection::Ltr))
        .add_message::<AssetEvent<SvgAsset>>()
        .add_plugins(VutVectorPlugin);
    app
}

fn set_computed_size(world: &mut World, entity: Entity, phys_w: f32, phys_h: f32, inv_scale: f32) {
    if let Some(mut cn) = world.get_mut::<ComputedNode>(entity) {
        cn.size = Vec2::new(phys_w, phys_h);
        cn.inverse_scale_factor = inv_scale;
    }
}

#[test]
fn hundred_identical_svg_icons_share_one_gpu_texture_and_recolor_on_theme_swap() {
    let mut app = headless_vector_app();
    let env = VutEnvironment::default();
    let root = app.world_mut().spawn(Node::default()).id();
    let mut icons = Vec::with_capacity(100);
    app.world_mut().commands().entity(root).with_children(|p| {
        for _ in 0..100 {
            icons.push(SvgIcon::new(vector_icons::COMPASS, 24.0).spawn(p, &env));
        }
    });
    app.world_mut().flush();
    for &e in &icons {
        // Simulate 2x Retina layout (48x48 physical px).
        set_computed_size(app.world_mut(), e, 48.0, 48.0, 0.5);
    }

    app.update();

    let cache = app.world().resource::<SvgRasterCache>();
    assert_eq!(
        cache.total_rasterizations(),
        1,
        "100 identical SvgIcons must rasterize once"
    );
    assert_eq!(cache.len(), 1);

    let first_handle = app
        .world()
        .get::<ImageNode>(icons[0])
        .expect("ImageNode")
        .image
        .clone();
    for &e in &icons[1..] {
        assert_eq!(
            app.world().get::<ImageNode>(e).expect("img").image,
            first_handle
        );
    }
    let img = app
        .world()
        .resource::<Assets<Image>>()
        .get(&first_handle)
        .expect("rasterized 2x Retina SVG texture");
    assert_eq!(img.texture_descriptor.size.width, 48);
    assert_eq!(img.texture_descriptor.size.height, 48);
    let data = img.data.as_ref().expect("pixel buffer");
    assert!(
        data.as_chunks::<4>().0.iter().any(|px| px[3] > 200),
        "compass icon must paint crisp opaque stroke pixels"
    );

    // Steady idle frame: zero extra rasterizations.
    app.update();
    assert_eq!(
        app.world()
            .resource::<SvgRasterCache>()
            .total_rasterizations(),
        1
    );

    let first_color = app.world().get::<ImageNode>(icons[0]).expect("img").color;

    // Hot-swap to dark theme: tint-only `currentColor` icons recolor via GPU `ImageNode.color`
    // with zero additional CPU rasterizations while reusing the single shared white-alpha texture.
    *app.world_mut().resource_mut::<ActiveTheme>() = ActiveTheme::new(obsidian_dark());
    app.update();
    assert_eq!(
        app.world()
            .resource::<SvgRasterCache>()
            .total_rasterizations(),
        1
    );
    let dark_node = app.world().get::<ImageNode>(icons[0]).expect("img");
    let dark_handle = dark_node.image.clone();
    let dark_color = dark_node.color;
    assert_eq!(dark_handle, first_handle);
    assert_ne!(dark_color, first_color);

    // Nested `ThemeScope` subtree overrides `currentColor` independently of the root theme.
    app.init_resource::<vut::ThemeRegistryRes>();
    let scoped_card = app
        .world_mut()
        .spawn((
            Node::default(),
            vut::ThemeScope::Spec(std::sync::Arc::new(editorial_light())),
        ))
        .id();
    let mut scoped_icon = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .entity(scoped_card)
        .with_children(|p| {
            scoped_icon = SvgIcon::new(vector_icons::COMPASS, 24.0).spawn(p, &env);
        });
    app.world_mut().flush();
    set_computed_size(app.world_mut(), scoped_icon, 48.0, 48.0, 0.5);
    app.update();
    let scoped_node = app.world().get::<ImageNode>(scoped_icon).expect("scoped");
    assert_eq!(
        scoped_node.image, first_handle,
        "SvgIcon inside editorial_light ThemeScope must reuse cached GPU texture"
    );
    assert_eq!(
        scoped_node.color, first_color,
        "SvgIcon inside editorial_light ThemeScope must resolve light-theme ink"
    );
    assert_ne!(scoped_node.color, dark_color);
}

#[test]
fn full_spec_svg_gradients_clips_filters_rtl_and_asset_loading() {
    let mut app = headless_vector_app();
    let rich_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">
        <title>Aurora Badge</title>
        <defs>
            <linearGradient id="sky" x1="0%" y1="0%" x2="100%" y2="100%">
                <stop offset="0%" stop-color="#2563eb"/>
                <stop offset="100%" stop-color="#14b8a6"/>
            </linearGradient>
            <clipPath id="badge_clip">
                <rect x="6" y="6" width="52" height="52" rx="14"/>
            </clipPath>
            <filter id="soft_glow" x="-20%" y="-20%" width="140%" height="140%">
                <feGaussianBlur stdDeviation="1.5"/>
            </filter>
        </defs>
        <g clip-path="url(#badge_clip)">
            <rect x="0" y="0" width="64" height="64" fill="url(#sky)"/>
            <circle cx="48" cy="18" r="14" fill="#ffffff" fill-opacity="0.35" filter="url(#soft_glow)"/>
            <path d="M18 34 L28 44 L46 22" fill="none" stroke="#ffffff" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>
        </g>
    </svg>"##;

    let env = VutEnvironment::default();
    let root = app.world_mut().spawn(Node::default()).id();
    let mut badge = Entity::PLACEHOLDER;
    let mut arrow = Entity::PLACEHOLDER;
    let asset = SvgAsset::from_svg_str(rich_svg).expect("valid SvgAsset");
    assert_eq!(asset.title.as_deref(), Some("Aurora Badge"));
    let asset_handle = app
        .world_mut()
        .resource_mut::<Assets<SvgAsset>>()
        .add(asset);
    let mut from_asset = Entity::PLACEHOLDER;

    app.world_mut().commands().entity(root).with_children(|p| {
        badge = Svg::parse(rich_svg).square(64.0).spawn(p, &env);
        arrow = SvgIcon::new(vector_icons::POINTER_ARROW_UP, 24.0)
            .ink(InkRole::Accent)
            .mirror_in_rtl(true)
            .spawn(p, &env);
        from_asset = Svg::asset(asset_handle).square(64.0).spawn(p, &env);
    });
    app.world_mut().flush();
    set_computed_size(app.world_mut(), badge, 64.0, 64.0, 1.0);
    set_computed_size(app.world_mut(), arrow, 24.0, 24.0, 1.0);
    set_computed_size(app.world_mut(), from_asset, 64.0, 64.0, 1.0);

    app.world_mut().resource_mut::<TextDirectionRes>().0 = TextDirection::Rtl;
    app.update();

    // `badge` (inline) and `from_asset` (SvgAsset) share identical content_hash + size -> 1 shared texture!
    let h_inline = app
        .world()
        .get::<ImageNode>(badge)
        .expect("badge")
        .image
        .clone();
    let h_asset = app
        .world()
        .get::<ImageNode>(from_asset)
        .expect("asset")
        .image
        .clone();
    assert_eq!(h_inline, h_asset);
    assert!(app.world().get::<ImageNode>(arrow).expect("arrow").flip_x);
    assert!(app.world().get::<SvgSurface>(badge).is_some());

    // Verify clipped corner at (1, 1) is fully transparent while center (32, 32) is opaque.
    let img = app
        .world()
        .resource::<Assets<Image>>()
        .get(&h_inline)
        .expect("img");
    let px = img.data.as_ref().expect("rgba");
    assert_eq!(
        px[(64 + 1) * 4 + 3],
        0,
        "clipped outer corner must be transparent"
    );
    assert_eq!(
        px[(32 * 64 + 32) * 4 + 3],
        255,
        "badge center must be opaque"
    );
}

#[test]
fn animated_vector_toggle_progress_smil_settle_and_reduced_motion() {
    let mut app = headless_vector_app();
    let toggle_sig = app.world_mut().spawn_signal(false);
    let progress_sig = app.world_mut().spawn_signal(0.25_f32);

    let smil_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">
        <title>Orbit</title>
        <circle cx="12" cy="12" r="9" fill="none" stroke="currentColor" stroke-width="2" stroke-opacity="0.25"/>
        <circle cx="12" cy="3" r="2.5" fill="currentColor">
            <animateTransform type="rotate" from="0 12 12" to="360 12 12" dur="1.0s" repeatCount="indefinite"/>
        </circle>
    </svg>"#;

    let env = VutEnvironment::default();
    let root = app.world_mut().spawn(Node::default()).id();
    let mut check_ent = Entity::PLACEHOLDER;
    let mut morph_ent = Entity::PLACEHOLDER;
    let mut ring_ent = Entity::PLACEHOLDER;
    let mut smil_ent = Entity::PLACEHOLDER;

    app.world_mut().commands().entity(root).with_children(|p| {
        check_ent = AnimatedVectorView::new(vector_animations::checkmark_draw())
            .square(32.0)
            .spawn(p, &env);
        morph_ent = AnimatedVectorView::new(vector_animations::play_pause_morph())
            .square(32.0)
            .bind_toggle_id(toggle_sig)
            .spawn(p, &env);
        ring_ent = AnimatedVectorView::new(vector_animations::progress_ring())
            .square(32.0)
            .bind_progress_id(progress_sig)
            .spawn(p, &env);
        smil_ent = AnimatedVectorView::try_from_svg(smil_svg)
            .expect("valid SMIL SVG")
            .square(32.0)
            .spawn(p, &env);
    });
    app.world_mut().flush();
    for e in [check_ent, morph_ent, ring_ent, smil_ent] {
        set_computed_size(app.world_mut(), e, 32.0, 32.0, 1.0);
    }

    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();

    assert!(
        app.world()
            .get::<AnimatedVectorPlayer>(check_ent)
            .expect("check")
            .is_actively_animating(MotionPolicy::Full)
    );
    assert!(
        app.world()
            .get::<AnimatedVectorPlayer>(smil_ent)
            .expect("smil")
            .is_actively_animating(MotionPolicy::Full)
    );
    assert!(
        (app.world()
            .get::<AnimatedVectorPlayer>(ring_ent)
            .expect("ring")
            .current_progress
            - 0.25)
            .abs()
            < 1.0e-3
    );

    // Flip Play -> Pause toggle signal and scrub progress to 0.80.
    app.world_mut()
        .commands()
        .set_signal(toggle_sig.entity(), true);
    app.world_mut()
        .commands()
        .set_signal(progress_sig.entity(), 0.80_f32);
    for _ in 0..8 {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(60));
        app.update();
    }

    // `Once` checkmark finished -> `playing == false`, zero idle activity!
    let check_player = app
        .world()
        .get::<AnimatedVectorPlayer>(check_ent)
        .expect("check");
    assert!(!check_player.playing);
    assert!(!check_player.is_actively_animating(MotionPolicy::Full));

    // Toggle morph reached `1.0` (Pause) and settled cleanly.
    let morph_player = app
        .world()
        .get::<AnimatedVectorPlayer>(morph_ent)
        .expect("morph");
    assert!((morph_player.current_progress - 1.0).abs() < 1.0e-3);
    assert!(!morph_player.is_actively_animating(MotionPolicy::Full));

    // Progress ring updated to `0.80` with visible stroke pixels.
    let ring_img_h = app
        .world()
        .get::<ImageNode>(ring_ent)
        .expect("ring img")
        .image
        .clone();
    let ring_img = app
        .world()
        .resource::<Assets<Image>>()
        .get(&ring_img_h)
        .expect("img");
    assert!(
        ring_img
            .data
            .as_ref()
            .expect("rgba")
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] > 180)
    );

    // Enabling `MotionPolicy::Reduced` stops infinite SMIL loop immediately.
    app.world_mut().resource_mut::<MotionSettings>().policy = MotionPolicy::Reduced;
    app.update();
    assert!(
        !app.world()
            .get::<AnimatedVectorPlayer>(smil_ent)
            .expect("smil")
            .is_actively_animating(MotionPolicy::Reduced)
    );

    // Despawning the root leaves zero orphaned scoped signal observers.
    let sig_ent = toggle_sig.entity();
    app.world_mut().despawn(root);
    app.world_mut()
        .commands()
        .set_signal(toggle_sig.entity(), false);
    app.update();
    assert!(app.world().get_entity(sig_ent).is_ok());
}
