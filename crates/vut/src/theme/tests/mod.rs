use bevy::prelude::*;

use super::{colors::*, tokens::*};

#[test]
fn test_default_is_tactile_studio() {
    let default = ThemeTokens::default();
    let teeneng = ThemeTokens::tactile_studio();
    assert_eq!(default.surface, teeneng.surface);
    assert_eq!(default.primary, teeneng.primary);
    assert_eq!(default.error, teeneng.error);
}

#[test]
fn test_all_presets_construct() {
    let presets: Vec<ThemeTokens> = vec![
        ThemeTokens::tactile_studio(),
        ThemeTokens::dark_modern(),
        ThemeTokens::light(),
        ThemeTokens::high_contrast(),
        ThemeTokens::midnight(),
        ThemeTokens::forest(),
    ];
    assert_eq!(presets.len(), 6);
    for (i, a) in presets.iter().enumerate() {
        for (j, b) in presets.iter().enumerate() {
            if i != j {
                assert_ne!(
                    a.surface, b.surface,
                    "presets {i} and {j} share the same surface"
                );
            }
        }
    }
}

#[test]
fn test_themed_color_category_flags() {
    assert!(ThemedColor::BackgroundSurface.is_background());
    assert!(!ThemedColor::BackgroundSurface.is_text());
    assert!(!ThemedColor::BackgroundSurface.is_border());

    assert!(ThemedColor::TextOnSurface.is_text());
    assert!(!ThemedColor::TextOnSurface.is_background());

    assert!(ThemedColor::BorderOutline.is_border());
    assert!(!ThemedColor::BorderOutline.is_text());
}

#[test]
fn test_themed_color_resolve() {
    let tokens = ThemeTokens::dark_modern();
    assert_eq!(
        tokens.resolve(&ThemedColor::BackgroundSurface),
        tokens.surface
    );
    assert_eq!(
        tokens.resolve(&ThemedColor::TextOnSurface),
        tokens.on_surface
    );
    assert_eq!(tokens.resolve(&ThemedColor::BorderOutline), tokens.outline);
    assert_eq!(
        tokens.resolve(&ThemedColor::BackgroundPrimary),
        tokens.primary
    );
    assert_eq!(
        tokens.resolve(&ThemedColor::TextOnPrimary),
        tokens.on_primary
    );
}

#[test]
fn test_tactile_palette_to_themed_color_conversion() {
    assert_eq!(
        ThemedColor::from(TactilePalette::ChassisDark),
        ThemedColor::BackgroundSurface
    );
    assert_eq!(
        ThemedColor::from(TactilePalette::SafetyOrange),
        ThemedColor::BackgroundPrimary
    );
    assert_eq!(
        ThemedColor::from(TactilePalette::SafetyCyan),
        ThemedColor::BackgroundSecondary
    );
    assert_eq!(
        ThemedColor::from(TactilePalette::SafetyRed),
        ThemedColor::BackgroundError
    );
}

#[test]
fn test_theme_switching_resolution() {
    let token = ThemedColor::BackgroundPrimary;
    let te = ThemeTokens::tactile_studio();
    let dm = ThemeTokens::dark_modern();
    let te_color = te.resolve(&token);
    let dm_color = dm.resolve(&token);
    assert_ne!(
        te_color, dm_color,
        "different themes should produce different primary colors"
    );
}

#[test]
fn test_metrics_shared_across_presets() {
    let te = ThemeTokens::tactile_studio();
    let lt = ThemeTokens::light();
    assert!((te.font_size_md - lt.font_size_md).abs() < f32::EPSILON);
    assert!((te.spacing_lg - lt.spacing_lg).abs() < f32::EPSILON);
    assert!((te.radius_md - lt.radius_md).abs() < f32::EPSILON);
    assert!((te.duration_fast - lt.duration_fast).abs() < f32::EPSILON);
}

#[test]
fn diurnal_color_blend_avoids_node_layout_churn_and_respects_theme_scope() {
    use vut_core::{ThemeBlender, tokens::presets};

    use crate::{RadiusRole, SurfaceRole, ThemeBlenderRes, ThemeScope, ThemedStyle, VutPlugin};

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutPlugin));

    let mut blender = ThemeBlender::diurnal(
        presets::warm_daylight(),
        presets::warm_sunset(),
        presets::midnight_glass(),
    );
    blender.enabled = true;
    blender.set_diurnal_clock(16.0, 0.0);
    app.world_mut().resource_mut::<ThemeBlenderRes>().0 = blender;

    let mut global_node = Entity::PLACEHOLDER;
    let mut scoped_child = Entity::PLACEHOLDER;
    let scope_spec = presets::obsidian_dark();

    for idx in 0..12 {
        let ent = app
            .world_mut()
            .spawn((
                Node::default(),
                BackgroundColor::default(),
                ThemedStyle {
                    surface: Some(SurfaceRole::Container),
                    radius: Some(RadiusRole::Md),
                    ..default()
                },
            ))
            .id();
        if idx == 0 {
            global_node = ent;
        }
    }

    app.world_mut()
        .spawn((
            Node::default(),
            ThemeScope::Spec(std::sync::Arc::new(scope_spec)),
        ))
        .with_children(|p| {
            scoped_child = p
                .spawn((
                    Node::default(),
                    BackgroundColor::default(),
                    ThemedStyle {
                        surface: Some(SurfaceRole::Container),
                        radius: Some(RadiusRole::Md),
                        ..default()
                    },
                ))
                .id();
        });

    app.update();
    app.update();

    let before_global = app.world().get::<BackgroundColor>(global_node).copied();
    let before_scoped = app.world().get::<BackgroundColor>(scoped_child).copied();

    app.world_mut().clear_trackers();
    app.world_mut()
        .resource_mut::<ThemeBlenderRes>()
        .0
        .set_diurnal_clock(19.5, 0.25);
    app.update();

    let after_global = app.world().get::<BackgroundColor>(global_node).copied();
    let after_scoped = app.world().get::<BackgroundColor>(scoped_child).copied();
    assert_ne!(
        before_global, after_global,
        "global themed nodes must update colors when diurnal clock advances"
    );
    assert_eq!(
        before_scoped, after_scoped,
        "ThemeScope subtree must preserve its local theme override"
    );
    let changed_nodes = app
        .world_mut()
        .query_filtered::<(), Changed<Node>>()
        .iter(app.world())
        .count();
    assert_eq!(
        changed_nodes, 0,
        "color-only diurnal theme blends must not trigger spurious Changed<Node> Taffy relayouts"
    );
}

#[test]
fn inherited_theme_scope_propagates_o1_slot_ids_and_accent_font_slot_resolves() {
    use vut_core::{FontSlot, FontSourceSpec, tokens::presets};

    use crate::{
        InheritedThemeScope, SurfaceRole, ThemeFonts, ThemeScope, ThemeScopeTable, ThemedStyle,
        VutGamePlugin,
    };

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));

    let scope_root = app
        .world_mut()
        .spawn((
            Node::default(),
            ThemeScope::Preset(String::from("warm_sunset")),
        ))
        .id();
    let mut grandchild = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .entity(scope_root)
        .with_children(|p| {
            p.spawn(Node::default()).with_children(|inner| {
                grandchild = inner
                    .spawn((
                        Node::default(),
                        ThemedStyle {
                            surface: Some(SurfaceRole::Container),
                            ..default()
                        },
                    ))
                    .id();
            });
        });

    app.update();
    app.update();

    let scope_id = app
        .world()
        .get::<InheritedThemeScope>(grandchild)
        .expect("grandchild must receive O(1) InheritedThemeScope")
        .0;
    assert_ne!(scope_id, 0);
    let table = app.world().resource::<ThemeScopeTable>();
    let fallback = presets::frosted_dark();
    let resolved = table.resolve(scope_id, &fallback);
    assert_eq!(resolved.id, "warm_sunset");

    // Verify FontSlot::Accent round-trip through TypographyScale and ThemeFonts.
    let mut spec = presets::warm_sunset();
    spec.typography.font_accent = FontSourceSpec::Families(String::from("Brush Script"));
    let mut fonts = ThemeFonts::default();
    fonts.sync_from_theme(&spec, None);
    assert_eq!(
        *spec.typography.font_for(FontSlot::Accent),
        spec.typography.font_accent
    );
    assert_eq!(fonts.ref_for(FontSlot::Accent), &fonts.accent);
}
