//! Regression and coverage tests for:
//! 1. High-resolution per-module SVG paths owned by every `TonaRackModule`
//! 2. Module list (`+ Module`) and `Minimap` node SVG icon rendering + HUD zoom invariance
//! 3. Paused startup transport policy on `wasm32`
//! 4. Progressive mid-zoom crisp `UiScale` re-commits during deep zoom-in

use std::collections::HashMap;

use bevy::{prelude::*, window::PrimaryWindow};
use tonarack::{
    core::module::{ModuleRegistry, ModuleTypeComponent},
    ui::{
        context_menu::{
            ContextMenuAction, ContextMenuItem, ContextMenuPlugin, ContextMenuState, MenuContext,
        },
        editor::{GraphCamera, GraphEditorWorld, GraphScaler, OverlayCamera, sync_graph_scale},
        interaction::InteractionState,
        library::should_autoplay_preset_for_target,
        theme::WorkspaceThemeMode,
        widgets::{
            Selected,
            minimap::{
                MinimapDot, MinimapDotIcon, spawn_minimap, sync_minimap_hud_scale, update_minimap,
            },
            node::NodeViewport,
            svg_icons::SvgIconsPlugin,
            svg_path::{
                MODULE_ICON_STROKE_WIDTH, MODULE_ICON_TEX_SIZE, MODULE_ICON_VIEWBOX, ModuleSvgIcon,
                ModuleSvgIconAtlas, hydrate_and_sync_module_svg_icons, parse_svg_path,
                rasterize_svg_path,
            },
        },
    },
};

#[test]
fn every_registered_module_has_valid_unique_high_res_svg_icon() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    assert!(
        registry.modules.len() >= 140,
        "Expected full registered module catalog, got {}",
        registry.modules.len()
    );

    let mut seen_paths: HashMap<&'static str, String> = HashMap::new();
    let mut names: Vec<&String> = registry.modules.keys().collect();
    names.sort();

    for name in names {
        let module = registry.modules.get(name).expect("registered module");
        let svg_path = module.icon_svg_path();
        let segments = parse_svg_path(svg_path).unwrap_or_else(|err| {
            panic!("Module '{name}' has invalid SVG path '{svg_path}': {err}")
        });
        assert!(
            !segments.is_empty(),
            "Module '{name}' SVG path must yield drawable segments"
        );
        for seg in &segments {
            for pt in [seg.start, seg.end] {
                assert!(
                    pt.x >= 0.0
                        && pt.x <= MODULE_ICON_VIEWBOX
                        && pt.y >= 0.0
                        && pt.y <= MODULE_ICON_VIEWBOX,
                    "Module '{name}' SVG coordinate {pt:?} exceeds 0..={MODULE_ICON_VIEWBOX} viewBox"
                );
            }
        }
        if let Some(prev_name) = seen_paths.insert(svg_path, name.clone()) {
            panic!(
                "Modules '{prev_name}' and '{name}' share duplicate icon_svg_path '{svg_path}'; \
                 each module must own a distinct SVG icon"
            );
        }

        let img = rasterize_svg_path(svg_path, MODULE_ICON_TEX_SIZE, MODULE_ICON_STROKE_WIDTH)
            .unwrap_or_else(|err| panic!("Failed to rasterize '{name}' SVG: {err}"));
        assert_eq!(img.texture_descriptor.size.width, MODULE_ICON_TEX_SIZE);
        assert_eq!(img.texture_descriptor.size.height, MODULE_ICON_TEX_SIZE);
        let active = img
            .data
            .as_ref()
            .expect("image pixels")
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 32)
            .count();
        assert!(
            active > 250 && active < (MODULE_ICON_TEX_SIZE * MODULE_ICON_TEX_SIZE) as usize,
            "Module '{name}' icon should rasterize cleanly at 128x128, got {active} active pixels"
        );
    }
}

#[test]
fn module_list_menu_spawns_high_res_svg_icon_for_each_card() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        TransformPlugin,
        bevy::text::TextPlugin,
        ContextMenuPlugin,
        SvgIconsPlugin,
    ));
    app.init_asset::<Image>();
    app.init_asset::<Font>();
    app.init_resource::<UiScale>();
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<InteractionState>();
    app.init_resource::<WorkspaceThemeMode>();
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.init_resource::<tonarack::audio::graph::AudioGraph>();
    app.init_resource::<tonarack::ui::library_browser::LibrarySizeState>();

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    app.insert_resource(registry);

    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(1280, 800),
            ..default()
        },
        PrimaryWindow,
    ));
    app.world_mut().spawn((Camera2d, OverlayCamera));

    // Open the global `+ Module` menu filtered to `"Osc"` so cards spawn and hydrate rapidly.
    {
        let mut state = app.world_mut().resource_mut::<ContextMenuState>();
        state.is_open = true;
        state.search_query = "Delay".to_string();
        state.context = MenuContext::Global;
    }

    for _ in 0..4 {
        app.update();
    }

    let spawn_cards: Vec<(Entity, String)> = app
        .world_mut()
        .query::<(Entity, &ContextMenuItem)>()
        .iter(app.world())
        .filter_map(|(e, item)| match &item.0 {
            ContextMenuAction::SpawnNode(name) => Some((e, name.clone())),
            _ => None,
        })
        .collect();
    assert!(
        !spawn_cards.is_empty(),
        "Global module list should spawn Delay-matching module cards"
    );

    let registry = app.world().resource::<ModuleRegistry>();
    let images = app.world().resource::<Assets<Image>>();
    for (card_ent, canonical_name) in spawn_cards {
        let expected_path = registry
            .get(&canonical_name)
            .expect("registered module")
            .icon_svg_path();
        let mut stack = vec![card_ent];
        let mut found_icon: Option<(Entity, &ModuleSvgIcon)> = None;
        while let Some(cur) = stack.pop() {
            if let Some(icon) = app.world().get::<ModuleSvgIcon>(cur) {
                found_icon = Some((cur, icon));
                break;
            }
            if let Some(children) = app.world().get::<Children>(cur) {
                stack.extend(children.iter());
            }
        }
        let (icon_ent, icon) = found_icon.unwrap_or_else(|| {
            panic!("Module card '{canonical_name}' must contain a ModuleSvgIcon")
        });
        assert_eq!(icon.path, expected_path);
        let img_node = app
            .world()
            .get::<ImageNode>(icon_ent)
            .expect("ModuleSvgIcon must hydrate into ImageNode");
        let img = images
            .get(&img_node.image)
            .expect("hydrated Image asset must exist");
        assert_eq!(img.texture_descriptor.size.width, MODULE_ICON_TEX_SIZE);
        assert_eq!(img.texture_descriptor.size.height, MODULE_ICON_TEX_SIZE);
    }
}

#[test]
fn minimap_displays_module_svg_icons_and_rescales_cleanly_on_zoom_commit() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), TransformPlugin));
    app.init_asset::<Image>();
    app.init_resource::<ModuleSvgIconAtlas>();
    app.insert_resource(UiScale(0.75));
    app.init_resource::<InteractionState>();
    app.init_resource::<WorkspaceThemeMode>();

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    let osc_path = registry.get("Oscillator").unwrap().icon_svg_path();
    let flt_path = registry.get("Ladder Filter").unwrap().icon_svg_path();
    app.insert_resource(registry);

    app.add_systems(Startup, spawn_minimap);
    app.add_systems(
        Update,
        (
            sync_minimap_hud_scale,
            update_minimap,
            ApplyDeferred,
            hydrate_and_sync_module_svg_icons,
        )
            .chain(),
    );

    app.world_mut().spawn((Camera2d, OverlayCamera));
    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(1440, 900),
            ..default()
        },
        PrimaryWindow,
    ));
    app.world_mut().spawn((
        GraphEditorWorld,
        Node {
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            ..default()
        },
    ));

    let osc_ent = app
        .world_mut()
        .spawn((
            Node {
                left: Val::Px(100.0),
                top: Val::Px(100.0),
                width: Val::Px(220.0),
                height: Val::Px(160.0),
                ..default()
            },
            NodeViewport,
            ModuleTypeComponent("Oscillator".to_string()),
        ))
        .id();
    let flt_ent = app
        .world_mut()
        .spawn((
            Node {
                left: Val::Px(420.0),
                top: Val::Px(120.0),
                width: Val::Px(220.0),
                height: Val::Px(160.0),
                ..default()
            },
            NodeViewport,
            Selected,
            ModuleTypeComponent("Ladder Filter".to_string()),
        ))
        .id();

    app.update();
    app.update();

    let dots: Vec<(Entity, Entity)> = app
        .world_mut()
        .query::<(Entity, &MinimapDot)>()
        .iter(app.world())
        .map(|(e, d)| (e, d.target_node))
        .collect();
    assert_eq!(dots.len(), 2, "Expected 2 minimap dots for 2 graph nodes");

    let mut icon_entities = Vec::new();
    for (dot_ent, target) in dots {
        let children = app
            .world()
            .get::<Children>(dot_ent)
            .expect("MinimapDot must own an icon child");
        let icon_ent = children
            .iter()
            .find(|&c| app.world().get::<MinimapDotIcon>(c).is_some())
            .expect("MinimapDot must contain MinimapDotIcon");
        let svg = app
            .world()
            .get::<ModuleSvgIcon>(icon_ent)
            .expect("MinimapDotIcon must carry ModuleSvgIcon");
        let expected_path = if target == osc_ent {
            osc_path
        } else {
            assert_eq!(target, flt_ent);
            flt_path
        };
        assert_eq!(svg.path, expected_path);
        assert!(
            app.world().get::<ImageNode>(icon_ent).is_some(),
            "MinimapDotIcon must hydrate immediately into ImageNode"
        );
        icon_entities.push(icon_ent);
    }

    // Record screen-space icon size at UiScale 0.75, then simulate a crisp zoom commit to 2.25.
    let initial_icon_screen_px = match app.world().get::<Node>(icon_entities[0]).unwrap().width {
        Val::Px(w) => w * 0.75,
        other => panic!("expected Px icon width, got {other:?}"),
    };
    assert!(initial_icon_screen_px >= 8.0);

    app.world_mut().resource_mut::<UiScale>().0 = 2.25;
    app.update();

    let rescaled_icon_screen_px = match app.world().get::<Node>(icon_entities[0]).unwrap().width {
        Val::Px(w) => w * 2.25,
        other => panic!("expected Px icon width after zoom commit, got {other:?}"),
    };
    assert!(
        (rescaled_icon_screen_px - initial_icon_screen_px).abs() < 0.25,
        "MinimapDotIcon screen size must stay HUD-invariant across UiScale commits \
         (initial={initial_icon_screen_px}, after={rescaled_icon_screen_px})"
    );

    // Switching to Dark theme updates the selected node's icon tint for high contrast on bright silver.
    *app.world_mut().resource_mut::<WorkspaceThemeMode>() = WorkspaceThemeMode::Dark;
    app.update();
    let dark_selected_icon_luma = {
        let mut luma = None;
        for (dot_ent, dot) in app
            .world_mut()
            .query::<(Entity, &MinimapDot)>()
            .iter(app.world())
        {
            if dot.target_node == flt_ent
                && let Some(children) = app.world().get::<Children>(dot_ent)
            {
                for &c in children {
                    if let Some(svg) = app.world().get::<ModuleSvgIcon>(c) {
                        let s = svg.color.to_srgba();
                        luma = Some(0.2126 * s.red + 0.7152 * s.green + 0.0722 * s.blue);
                    }
                }
            }
        }
        luma.expect("selected dark icon")
    };
    assert!(
        dark_selected_icon_luma < 0.25,
        "Selected minimap icon in Dark mode must switch to dark ink on bright silver fill, got luma={dark_selected_icon_luma}"
    );
}

#[test]
fn web_initial_preset_starts_paused_while_desktop_and_subsequent_loads_autoplay() {
    assert!(
        !should_autoplay_preset_for_target(true, true),
        "Web (wasm32) must start paused on initial preset load until user taps Play"
    );
    assert!(
        should_autoplay_preset_for_target(true, false),
        "Subsequent user-initiated preset loads on web should auto-play"
    );
    assert!(
        should_autoplay_preset_for_target(false, true),
        "Native desktop startup preset should continue auto-playing"
    );
    assert!(
        should_autoplay_preset_for_target(false, false),
        "Native desktop subsequent preset loads should auto-play"
    );
}

#[test]
fn progressive_mid_zoom_commits_crisp_raster_tiers_during_deep_zoom_in() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.insert_resource(UiScale(0.60));
    app.insert_resource(InteractionState {
        zoom_level: 0.60,
        target_zoom_level: 0.60,
        user_has_navigated: false,
        ..default()
    });
    app.add_systems(Update, sync_graph_scale);

    let scaler = app
        .world_mut()
        .spawn((
            GraphScaler,
            Transform::default(),
            UiTransform::default(),
            Node::default(),
        ))
        .id();
    app.world_mut().spawn((
        GraphCamera,
        Projection::Orthographic(OrthographicProjection::default_2d()),
    ));

    // Initial unnavigated frame sets baseline 0.60.
    app.update();
    assert!((app.world().resource::<UiScale>().0 - 0.60).abs() < 1e-4);

    // Continuously zoom in from 0.60 -> 3.00 across 24 active motion frames (never stationary!).
    let mut raster_commits = 0usize;
    let mut max_residual_upscale = 0.0_f32;
    let mut prev_ui_scale = app.world().resource::<UiScale>().0;
    {
        let mut is = app.world_mut().resource_mut::<InteractionState>();
        is.user_has_navigated = true;
        is.target_zoom_level = 3.00;
    }

    for step in 1..=24 {
        let frac = step as f32 / 24.0;
        let zoom = 0.60 + (3.00 - 0.60) * frac;
        app.world_mut()
            .resource_mut::<InteractionState>()
            .zoom_level = zoom;
        app.update();

        let cur_ui_scale = app.world().resource::<UiScale>().0;
        if (cur_ui_scale - prev_ui_scale).abs() > 1e-4 {
            raster_commits += 1;
            prev_ui_scale = cur_ui_scale;
        }
        let residual = app.world().get::<UiTransform>(scaler).unwrap().scale.x;
        max_residual_upscale = max_residual_upscale.max(residual);
    }

    assert!(
        (2..=7).contains(&raster_commits),
        "Expected bounded progressive mid-zoom commits (2..=7) across a 5x zoom-in, got {raster_commits}"
    );
    assert!(
        max_residual_upscale <= 1.38,
        "GPU residual upscale must stay sharp (<= 1.38x) during deep zoom-in instead of stretching 5x blurry, got {max_residual_upscale:.3}x"
    );

    // After 3 stationary settle frames, UiScale is within the 3% crisp band of 3.00
    // (either already committed near 2.99 by predictive mid-zoom lead or settled 1:1).
    for _ in 0..4 {
        app.update();
    }
    let settled_ui_scale = app.world().resource::<UiScale>().0;
    assert!(
        (settled_ui_scale - 3.00).abs() <= 3.00 * 0.031,
        "Settled UiScale must stay within 3% crisp band of 3.00, got {settled_ui_scale}"
    );
    let final_residual = app.world().get::<UiTransform>(scaler).unwrap().scale;
    assert!(
        (final_residual.x - 1.0).abs() <= 0.031 && (final_residual.y - 1.0).abs() <= 0.031,
        "Settled GraphScaler residual must be near 1:1 (<= 3% delta), got {final_residual:?}"
    );
}
