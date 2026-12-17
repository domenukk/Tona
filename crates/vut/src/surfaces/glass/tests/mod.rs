//! Unit tests for `VutGlassPlugin`, multi-camera backdrops, flat-theme switches, and
//! [`MaterialInternCache`](crate::surfaces::MaterialInternCache) batching.

use super::*;

#[test]
fn per_panel_blur_mip_lod_and_quality_levels_are_monotonic_and_nan_safe() {
    let fine = compute_blur_mip_lod(6.0, 3);
    let medium = compute_blur_mip_lod(15.5, 3);
    let deep = compute_blur_mip_lod(28.0, 3);
    assert!(fine < 0.2);
    assert!((medium - 1.0).abs() < 1e-4);
    assert!((deep - 2.0).abs() < 1e-4);
    assert!(fine < medium && medium < deep);
    assert_eq!(compute_blur_mip_lod(f32::NAN, 3), 0.0);
    assert_eq!(GlassConfig::from_quality_level(0, false).mip_levels(), 0);
    assert_eq!(GlassConfig::mobile_web_compat().mip_levels(), 1);
    assert_eq!(GlassConfig::from_quality_level(2, false).mip_levels(), 2);
    assert_eq!(GlassConfig::from_quality_level(3, false).mip_levels(), 3);
    assert_eq!(GlassConfig::from_quality_level(3, true).mip_levels(), 0);
}

#[test]
fn multi_camera_glass_surfaces_receive_isolated_backdrop_pyramids() {
    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .init_resource::<Assets<GlassUiMaterial>>()
        .add_plugins((crate::theme::VutThemePlugin, VutGlassPlugin));
    app.world_mut().resource_mut::<ActiveTheme>().0 =
        vut_core::tokens::presets::frosted_dark().into();

    let cam_ent_a = app
        .world_mut()
        .spawn(Camera {
            is_active: true,
            ..default()
        })
        .id();
    let cam_ent_b = app
        .world_mut()
        .spawn(Camera {
            is_active: true,
            ..default()
        })
        .id();

    let panel_a = app
        .world_mut()
        .spawn((
            Node::default(),
            UiTargetCamera(cam_ent_a),
            GlassSurface::frosted_with_blur(2, 6.0),
        ))
        .id();
    let panel_b = app
        .world_mut()
        .spawn((
            Node::default(),
            UiTargetCamera(cam_ent_b),
            GlassSurface::frosted_with_blur(4, 28.0),
        ))
        .id();

    app.update();
    app.update();

    let mats = app.world().resource::<Assets<GlassUiMaterial>>();
    let mat_a = mats
        .get(
            &app.world()
                .get::<MaterialNode<GlassUiMaterial>>(panel_a)
                .expect("mat a")
                .0,
        )
        .expect("asset a");
    let mat_b = mats
        .get(
            &app.world()
                .get::<MaterialNode<GlassUiMaterial>>(panel_b)
                .expect("mat b")
                .0,
        )
        .expect("asset b");

    assert_ne!(mat_a.backdrop.id(), mat_b.backdrop.id());
    assert!(app.world().get::<CameraBackdropBlur>(cam_ent_a).is_some());
    assert!(app.world().get::<CameraBackdropBlur>(cam_ent_b).is_some());
}

#[test]
fn embedded_surface_shaders_register_at_exact_loaded_uris() {
    let mut app = App::new();
    app.add_plugins((
        TaskPoolPlugin {
            task_pool_options: TaskPoolOptions::with_num_threads(2),
        },
        AssetPlugin::default(),
    ))
    .init_asset::<Shader>()
    .init_asset::<Image>()
    .init_asset::<GlassUiMaterial>()
    .init_asset::<crate::surfaces::InsetShadowMaterial>()
    .init_asset::<crate::surfaces::IconUiMaterial>()
    .init_asset::<crate::surfaces::StyledContourMaterial>()
    .add_plugins((
        crate::theme::VutThemePlugin,
        crate::surfaces::VutSurfacesPlugin,
    ));

    let registry = app
        .world()
        .resource::<bevy::asset::io::embedded::EmbeddedAssetRegistry>();
    for path in [
        "vut/surfaces/glass/kawase.wesl",
        "vut/surfaces/glass/glass.wesl",
        "vut/surfaces/icon/icon.wesl",
        "vut/surfaces/inset_shadow/inset_shadow.wesl",
        "vut/surfaces/contour/contour_sdf.wesl",
        "vut/surfaces/contour/contour.wesl",
    ] {
        let data = registry
            .remove_asset(std::path::Path::new(path))
            .unwrap_or_else(|| panic!("missing embedded shader '{path}'"));
        assert!(
            !data.value().is_empty(),
            "embedded shader '{path}' was empty"
        );
    }
}

#[test]
fn flat_theme_switches_glass_in_place_to_zero_blur_and_packs_vibes_on_live_glass() {
    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .init_resource::<Assets<GlassUiMaterial>>()
        .add_plugins((crate::theme::VutThemePlugin, VutGlassPlugin));
    app.world_mut().resource_mut::<ActiveTheme>().0 =
        vut_core::tokens::presets::frosted_dark().into();

    let cam = app
        .world_mut()
        .spawn(Camera {
            is_active: true,
            ..default()
        })
        .id();
    let panel = app
        .world_mut()
        .spawn((
            Node::default(),
            UiTargetCamera(cam),
            GlassSurface::frosted(2),
            GlassVibe::fractal_aurora().with_tilt(Vec2::new(0.4, -0.2)),
        ))
        .id();

    app.update();
    app.update();

    let mat_handle = app
        .world()
        .get::<MaterialNode<GlassUiMaterial>>(panel)
        .map(|m| m.0.clone());
    let Some(handle) = mat_handle else {
        panic!("GlassUiMaterial handle missing on live frosted theme");
    };
    let live_u = app
        .world()
        .resource::<Assets<GlassUiMaterial>>()
        .get(&handle)
        .map(|m| m.uniform);
    let Some(u) = live_u else {
        panic!("live GlassUiMaterial asset missing");
    };
    assert!(u.flags.w >= 1.0);
    assert_eq!(u.vibes.w, 3.0);
    assert!((u.tilt.x - 0.4).abs() < 1e-4);

    // Switching to flat mobile_native_light must keep the MaterialNode in-place (zero churn)
    // while turning off blur (flags.w == 0.0) and vibes (vibes.w == 0.0).
    app.world_mut().resource_mut::<ActiveTheme>().0 =
        vut_core::tokens::presets::mobile_native_light().into();
    app.update();

    assert!(
        app.world()
            .get::<MaterialNode<GlassUiMaterial>>(panel)
            .is_some()
    );
    let flat_u = app
        .world()
        .resource::<Assets<GlassUiMaterial>>()
        .get(&handle)
        .map(|m| m.uniform);
    let Some(fu) = flat_u else {
        panic!("flat GlassUiMaterial asset missing");
    };
    assert_eq!(fu.flags.w, 0.0);
    assert_eq!(fu.vibes.w, 0.0);
}

#[test]
fn static_glass_panels_share_one_asset_id_while_animating_vibe_detaches() {
    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .init_resource::<Assets<GlassUiMaterial>>()
        .add_plugins((crate::theme::VutThemePlugin, VutGlassPlugin));
    app.world_mut().resource_mut::<ActiveTheme>().0 =
        vut_core::tokens::presets::frosted_dark().into();

    let cam = app
        .world_mut()
        .spawn(Camera {
            is_active: true,
            ..default()
        })
        .id();

    let mut static_panels = Vec::with_capacity(40);
    for _ in 0..40 {
        static_panels.push(
            app.world_mut()
                .spawn((
                    Node::default(),
                    UiTargetCamera(cam),
                    GlassSurface::frosted(2),
                ))
                .id(),
        );
    }

    app.update();
    app.update();

    let shared_id = app
        .world()
        .get::<MaterialNode<GlassUiMaterial>>(static_panels[0])
        .expect("static glass mat")
        .0
        .id();
    for &ent in &static_panels[1..] {
        let id = app
            .world()
            .get::<MaterialNode<GlassUiMaterial>>(ent)
            .expect("peer glass mat")
            .0
            .id();
        assert_eq!(
            id, shared_id,
            "identical static glass panels must share 1 AssetId"
        );
    }
    assert_eq!(
        app.world().resource::<Assets<GlassUiMaterial>>().len(),
        1,
        "40 identical static glass panels must allocate exactly 1 GPU material asset"
    );

    // Attach an animating GlassVibe to panel 0 -> detaches to a private handle while the other
    // 39 panels remain untouched on the shared AssetId.
    app.world_mut()
        .entity_mut(static_panels[0])
        .insert(GlassVibe::caustic_shimmer());
    app.update();

    let detached_id = app
        .world()
        .get::<MaterialNode<GlassUiMaterial>>(static_panels[0])
        .expect("detached mat")
        .0
        .id();
    let peer_id = app
        .world()
        .get::<MaterialNode<GlassUiMaterial>>(static_panels[1])
        .expect("peer mat")
        .0
        .id();
    assert_ne!(detached_id, shared_id);
    assert_eq!(peer_id, shared_id);
    assert_eq!(app.world().resource::<Assets<GlassUiMaterial>>().len(), 2);
}

#[test]
fn contoured_glass_sets_passthrough_pickable_and_avoids_hit_mask_churn_under_vibe() {
    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .init_resource::<Assets<GlassUiMaterial>>()
        .add_plugins((crate::theme::VutThemePlugin, VutGlassPlugin));
    app.world_mut().resource_mut::<ActiveTheme>().0 =
        vut_core::tokens::presets::frosted_dark().into();

    let cam = app
        .world_mut()
        .spawn(Camera {
            is_active: true,
            ..default()
        })
        .id();

    let mut surf = GlassSurface::liquid(12.0, 0.2);
    surf.contour = Some(vut_core::ShapeContour::ChamferedOctagon { chamfer_px: 12.0 });
    let panel = app
        .world_mut()
        .spawn((
            Node::default(),
            UiTargetCamera(cam),
            surf,
            GlassVibe::caustic_shimmer(),
        ))
        .id();

    app.update();
    app.update();

    let pick = app.world().get::<Pickable>(panel).expect("pickable");
    assert!(pick.is_hoverable && !pick.should_block_lower);
    let mask = app
        .world()
        .get::<crate::surfaces::ContourHitMask>(panel)
        .expect("contour hit mask");
    assert!(mask.block_lower_when_hit);

    // Advance animated GlassVibe phase: ContourHitMask must NOT be re-inserted or marked Changed.
    app.world_mut().clear_trackers();
    app.world_mut()
        .get_mut::<GlassVibe>(panel)
        .expect("vibe")
        .phase_secs += 0.25;
    app.update();

    assert!(
        !app.world()
            .entity(panel)
            .get_ref::<crate::surfaces::ContourHitMask>()
            .expect("mask ref")
            .is_changed(),
        "Animating GlassVibe on a contoured glass panel must not churn ContourHitMask"
    );

    let glass_src = crate::shaders::primary_wesl_source(crate::shaders::glass::PRECOMPILED_POINTS);
    assert!(glass_src.contains("let in_catchlight = dist > -2.15;"));
    assert!(glass_src.contains("let in_bevel = refraction > 0.001 && dist > -bevel_px;"));
    const { assert!(crate::shaders::glass::HAS_PORTABLE_FALLBACK) };
    const { assert!(crate::shaders::kawase::HAS_PORTABLE_FALLBACK) };
}
