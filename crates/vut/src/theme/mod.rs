//! Pluggable 3-tier `vut-core` theming system and Bevy asset loader.
//!
//! Supports external `.theme.ron`, `.theme.json`, and W3C DTCG `.tokens.json` files,
//! typography roles, hierarchical [`ThemeScope`] subtrees, and legacy [`ThemeTokens`].

pub mod assets;
/// `colors` module.
pub mod colors;
/// `extensions` module.
pub mod extensions;
/// `systems` module.
pub mod systems;
#[cfg(test)]
mod tests;
/// `tokens` module.
pub mod tokens;
pub mod v2;

pub use assets::{ThemeManifestAsset, ThemeManifestAssetLoader};
use bevy::prelude::*;
pub use colors::*;
pub use extensions::*;
pub use systems::*;
pub use tokens::*;
use v2::enhance_font_atlas_contrast;
pub use v2::{
    ActiveTheme, BorderRole, InheritedThemeScope, InkRole, RadiusRole, SelectThemeId,
    SetActiveTheme, SurfaceRole, ThemeAssetBinding, ThemeBlenderRes, ThemeFonts, ThemeRegistryRes,
    ThemeScope, ThemeScopeTable, ThemedStyle, UiDisabled, UiSelected, bevy_to_rgba,
    propagate_inherited_theme_scopes, resolve_entity_theme, resolve_entity_theme_fast,
    rgba_to_bevy, snap_ui_text_glyphs_to_pixel_grid, sync_active_theme_sources,
    sync_themed_styles_system, theme_spec_to_legacy_tokens,
};

/// Vut theme plugin component.
#[derive(Debug)]
pub struct VutThemePlugin;

impl Plugin for VutThemePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ThemeTokens>();
        app.init_resource::<ActiveTheme>();
        app.init_resource::<ThemeRegistryRes>();
        app.init_resource::<ThemeScopeTable>();
        app.init_resource::<ThemeAssetBinding>();
        app.init_resource::<ThemeBlenderRes>();
        app.init_resource::<ThemeFonts>();
        app.register_type::<ThemeTokens>();
        app.register_type::<ThemedColor>();
        app.add_message::<ToggleTheme>();
        app.add_message::<ApplyTheme>();
        app.add_message::<LoadTheme>();
        app.add_message::<SelectThemeId>();
        app.add_message::<SetActiveTheme>();
        app.add_message::<AssetEvent<ThemeManifestAsset>>();
        if app.world().contains_resource::<AssetServer>() {
            app.init_asset::<ThemeManifestAsset>();
            app.init_asset_loader::<ThemeManifestAssetLoader>();
        }
        app.add_systems(
            Update,
            (
                sync_active_theme_sources,
                sync_mood_theme_system.run_if(is_mood_theme_enabled),
                handle_toggle_theme,
                handle_apply_theme,
                handle_load_theme,
                propagate_theme_changes.run_if(should_propagate_legacy_theme),
                apply_theme_to_new_entities.run_if(any_with_component::<ThemedColor>),
            )
                .chain(),
        );
        // Frame-0 pre-layout sync ensures newly spawned ThemedStyle nodes never flash defaults,
        // with top-down O(1) InheritedThemeScope propagation running strictly before style sync.
        app.add_systems(
            PostUpdate,
            (
                propagate_inherited_theme_scopes.run_if(should_propagate_theme_scopes),
                sync_themed_styles_system.run_if(any_with_component::<ThemedStyle>),
            )
                .chain()
                .before(bevy::ui::UiSystems::Layout),
        )
        // Pixel-grid snap hinted UI text glyphs strictly on Changed<TextLayoutInfo> after
        // bevy_ui::widget::text_system so vertical stems ('I', 'l') never smear across pixels.
        .add_systems(
            PostUpdate,
            (
                snap_ui_text_glyphs_to_pixel_grid
                    .run_if(any_with_component::<bevy::text::TextLayoutInfo>)
                    .after(crate::animations::update_flip_layouts)
                    .after(crate::animations::update_sliding_indicators),
                enhance_font_atlas_contrast
                    .run_if(resource_exists_and_changed::<bevy::text::FontAtlasSet>),
            )
                .after(bevy::ui::UiSystems::PostLayout),
        );
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemCondition requires pass-by-value"
)]
fn is_mood_theme_enabled(mood: Option<Res<'_, MoodThemeBlend>>) -> bool {
    mood.as_deref().is_some_and(|m| m.enabled)
}

type DirtyLegacyScopeFilter = Or<(Added<InheritedThemeScope>, Changed<InheritedThemeScope>)>;

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemCondition requires pass-by-value"
)]
fn should_propagate_legacy_theme(
    theme: Res<'_, ThemeTokens>,
    themed: Query<'_, '_, (), With<ThemedColor>>,
    changed_scopes: Query<'_, '_, (), Changed<ThemeScope>>,
    changed_inherited: Query<'_, '_, (), DirtyLegacyScopeFilter>,
) -> bool {
    !themed.is_empty()
        && (theme.is_changed() || !changed_scopes.is_empty() || !changed_inherited.is_empty())
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemCondition requires pass-by-value"
)]
fn should_propagate_theme_scopes(
    scopes: Query<'_, '_, (), With<ThemeScope>>,
    table: Res<'_, ThemeScopeTable>,
) -> bool {
    !scopes.is_empty() || !table.scopes.is_empty()
}
