//! VUT v2 pluggable 3-tier theme runtime (`ActiveTheme`, `ThemeRegistryRes`, `ThemeFonts`, `ThemedStyle`, `ThemeScope`).
//!
//! Supports hot-reloaded external manifests, non-destructive state layers, hierarchical subtrees,
//! and generalized multi-anchor blending.

mod sync;

use alloc::sync::Arc;

use bevy::{
    prelude::*,
    text::{FontFeatureTag, FontFeatures, FontSize, FontSource, FontWeight},
};
pub use sync::{
    ProcessedGlyphCounts, ThemedStyleContext, enhance_font_atlas_contrast,
    snap_ui_text_glyphs_to_pixel_grid, sync_themed_styles_system,
};
use vut_core::{
    FontSlot, FontSourceSpec, RgbaColor, TextRole, ThemeBlender, ThemeError, ThemeFormat,
    ThemeRegistry, ThemeSpec,
};

use super::{ThemeTokens, assets::ThemeManifestAsset};

/// Converts a `#![no_std]` `vut_core::RgbaColor` into a Bevy `Color`.
#[inline]
#[must_use]
pub const fn rgba_to_bevy(c: RgbaColor) -> Color {
    Color::srgba(c.r, c.g, c.b, c.a)
}

/// Converts a Bevy `Color` into a `#![no_std]` `vut_core::RgbaColor`.
#[inline]
#[must_use]
pub fn bevy_to_rgba(c: Color) -> RgbaColor {
    let s = c.to_srgba();
    RgbaColor::new(s.red, s.green, s.blue, s.alpha)
}

/// Converts a full [`ThemeSpec`] into legacy [`ThemeTokens`] so existing widgets stay 100% in sync.
#[must_use]
pub fn theme_spec_to_legacy_tokens(spec: &ThemeSpec) -> ThemeTokens {
    let c = &spec.colors;
    ThemeTokens {
        surface: rgba_to_bevy(c.surface),
        surface_dim: rgba_to_bevy(c.surface_dim),
        surface_bright: rgba_to_bevy(c.surface_bright),
        surface_container: rgba_to_bevy(c.surface_container),
        surface_container_high: rgba_to_bevy(c.surface_container_high),
        on_surface: rgba_to_bevy(c.on_surface),
        on_surface_variant: rgba_to_bevy(c.on_surface_muted),
        primary: rgba_to_bevy(c.primary.solid),
        on_primary: rgba_to_bevy(c.primary.on_solid),
        primary_container: rgba_to_bevy(c.primary.soft),
        on_primary_container: rgba_to_bevy(c.primary.on_soft),
        secondary: rgba_to_bevy(c.secondary.solid),
        on_secondary: rgba_to_bevy(c.secondary.on_solid),
        tertiary: rgba_to_bevy(c.tertiary.solid),
        on_tertiary: rgba_to_bevy(c.tertiary.on_solid),
        error: rgba_to_bevy(c.danger.solid),
        on_error: rgba_to_bevy(c.danger.on_solid),
        success: rgba_to_bevy(c.success.solid),
        warning: rgba_to_bevy(c.warning.solid),
        outline: rgba_to_bevy(c.outline),
        outline_variant: rgba_to_bevy(c.outline_subtle),
        focus_ring: rgba_to_bevy(spec.focus_ring.color),
        scrim: rgba_to_bevy(c.scrim),
        font_size_xs: spec.typography.caption.size_rem * 16.0,
        font_size_sm: spec.typography.body_sm.size_rem * 16.0,
        font_size_md: spec.typography.body.size_rem * 16.0,
        font_size_lg: spec.typography.headline.size_rem * 16.0,
        font_size_xl: spec.typography.display_md.size_rem * 16.0,
        font_size_2xl: spec.typography.display_lg.size_rem * 16.0,
        spacing_xs: spec.spacing.xs * 16.0,
        spacing_sm: spec.spacing.sm * 16.0,
        spacing_md: spec.spacing.md * 16.0,
        spacing_lg: spec.spacing.lg * 16.0,
        spacing_xl: spec.spacing.xl * 16.0,
        spacing_2xl: spec.spacing.xxl * 16.0,
        radius_none: spec.radius.none * 16.0,
        radius_sm: spec.radius.sm * 16.0,
        radius_md: spec.radius.md * 16.0,
        radius_lg: spec.radius.lg * 16.0,
        radius_full: spec.radius.full * 16.0,
        duration_instant: spec.motion.duration_instant,
        duration_fast: spec.motion.duration_fast,
        duration_normal: spec.motion.duration_normal,
        duration_slow: spec.motion.duration_slow,
        shadow_sm: 2.0,
        shadow_md: 6.0,
        shadow_lg: 14.0,
        outline_width: spec.outline_width,
    }
}

/// Active global 3-tier theme resource (`Arc`-shared for cheap subtree scoping).
#[derive(Resource, Debug, Clone)]
pub struct ActiveTheme(pub Arc<ThemeSpec>);

impl Default for ActiveTheme {
    fn default() -> Self {
        Self(Arc::new(vut_core::tokens::presets::obsidian_dark()))
    }
}

impl ActiveTheme {
    /// Creates an active theme from any [`ThemeSpec`].
    #[must_use]
    pub fn new(spec: ThemeSpec) -> Self {
        Self(Arc::new(spec))
    }

    /// Borrows the underlying [`ThemeSpec`].
    #[must_use]
    pub fn spec(&self) -> &ThemeSpec {
        &self.0
    }
}

/// Pluggable Bevy resource wrapping [`ThemeRegistry`] (built-in + runtime + asset-loaded themes).
#[derive(Resource, Debug, Clone, Default)]
pub struct ThemeRegistryRes(pub ThemeRegistry);

impl ThemeRegistryRes {
    /// Registers an external `.theme.ron`, `.theme.json`, or W3C `.tokens.json` document from memory.
    ///
    /// # Errors
    /// Propagates [`ThemeError`] loudly on parse/schema/cycle errors.
    pub fn register_from_str(
        &mut self,
        input: &str,
        format: ThemeFormat,
    ) -> Result<&ThemeSpec, ThemeError> {
        self.0.register_from_str(input, format)
    }
}

/// Optional binding pointing to a hot-reloadable [`ThemeManifestAsset`] loaded via `AssetServer`.
#[derive(Resource, Debug, Clone, Default)]
pub struct ThemeAssetBinding {
    /// Active external theme asset handle; hot-reloading the file on disk updates [`ActiveTheme`] live.
    pub handle: Option<Handle<ThemeManifestAsset>>,
}

/// Generalized multi-anchor theme blender resource (diurnal cycles, weather, audio energy, etc.).
#[derive(Resource, Debug, Clone, Default)]
pub struct ThemeBlenderRes(pub ThemeBlender);

/// Message switching [`ActiveTheme`] by registered theme ID.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct SelectThemeId(pub String);

/// Message switching [`ActiveTheme`] to a concrete [`ThemeSpec`].
#[derive(Message, Debug, Clone)]
pub struct SetActiveTheme(pub ThemeSpec);

/// Resolved font-slot cache mapping [`FontSlot`] -> Bevy `0.20` Parley [`FontSource`].
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct ThemeFonts {
    /// Resolved sans-serif font source.
    pub sans: FontSource,
    /// Resolved display headline font source.
    pub display: FontSource,
    /// Resolved serif font source.
    pub serif: FontSource,
    /// Resolved monospace font source.
    pub mono: FontSource,
    /// Resolved icon font source.
    pub icon: FontSource,
    /// Resolved expressive accent / brush / script font source.
    pub accent: FontSource,
}

pub(super) fn cached_font_features(tabular: bool) -> &'static FontFeatures {
    static TABULAR: std::sync::OnceLock<FontFeatures> = std::sync::OnceLock::new();
    static STANDARD: std::sync::OnceLock<FontFeatures> = std::sync::OnceLock::new();
    if tabular {
        TABULAR.get_or_init(|| {
            FontFeatures::builder()
                .enable(FontFeatureTag::TABULAR_FIGURES)
                .build()
        })
    } else {
        STANDARD.get_or_init(FontFeatures::default)
    }
}

impl ThemeFonts {
    /// Resolves a [`FontSourceSpec`] via optional `AssetServer` into a Bevy `0.20` [`FontSource`].
    ///
    /// Generic OS font families resolve to Bevy's guaranteed embedded default font unless an
    /// explicit `.ttf`/`.otf` [`FontSourceSpec::Asset`] handle is configured, preventing blank
    /// text when `system_font_discovery` is unavailable (headless Linux, WASM, Android).
    #[must_use]
    pub fn resolve_source(spec: &FontSourceSpec, assets: Option<&AssetServer>) -> FontSource {
        match spec {
            FontSourceSpec::Asset(path) => assets.map_or_else(FontSource::default, |srv| {
                FontSource::Handle(srv.load(path.clone()))
            }),
            FontSourceSpec::Default
            | FontSourceSpec::Families(_)
            | FontSourceSpec::SystemUi
            | FontSourceSpec::UiMonospace
            | FontSourceSpec::UiSerif
            | FontSourceSpec::UiRounded => FontSource::default(),
        }
    }

    /// Rebuilds all 6 font slots from `theme`.
    pub fn sync_from_theme(&mut self, theme: &ThemeSpec, assets: Option<&AssetServer>) {
        self.sans = Self::resolve_source(&theme.typography.font_sans, assets);
        self.display = Self::resolve_source(&theme.typography.font_display, assets);
        self.serif = Self::resolve_source(&theme.typography.font_serif, assets);
        self.mono = Self::resolve_source(&theme.typography.font_mono, assets);
        self.icon = Self::resolve_source(&theme.typography.font_icon, assets);
        self.accent = Self::resolve_source(&theme.typography.font_accent, assets);
    }

    /// Borrows the resolved [`FontSource`] for `slot` without cloning.
    #[inline]
    #[must_use]
    pub const fn ref_for(&self, slot: FontSlot) -> &FontSource {
        match slot {
            FontSlot::Sans => &self.sans,
            FontSlot::Display => &self.display,
            FontSlot::Serif => &self.serif,
            FontSlot::Mono => &self.mono,
            FontSlot::Icon => &self.icon,
            FontSlot::Accent => &self.accent,
        }
    }

    /// Borrows the resolved [`FontSource`] for `spec`, promoting static single-weight
    /// `FontSlot::Sans` `.ttf` handles to `display` (`SemiBold`) when `spec.weight >= 500`.
    #[inline]
    #[must_use]
    pub const fn ref_for_role_spec(&self, spec: vut_core::TypographyRoleSpec) -> &FontSource {
        if matches!(spec.slot, FontSlot::Sans)
            && spec.weight >= 500
            && matches!(self.sans, FontSource::Handle(_))
            && matches!(self.display, FontSource::Handle(_))
        {
            return &self.display;
        }
        self.ref_for(spec.slot)
    }

    /// Returns the resolved [`FontSource`] for `slot`.
    #[must_use]
    pub fn get(&self, slot: FontSlot) -> FontSource {
        self.ref_for(slot).clone()
    }

    /// Builds a complete Bevy `0.20` [`TextFont`] for `role` from `theme`.
    #[must_use]
    pub fn text_font(&self, theme: &ThemeSpec, role: TextRole) -> TextFont {
        let spec = theme.typography.role(role);
        TextFont {
            font: self.ref_for_role_spec(spec).clone(),
            font_size: FontSize::Rem(spec.size_rem),
            weight: FontWeight(spec.weight),
            font_features: cached_font_features(spec.tabular_nums).clone(),
            ..default()
        }
    }
}

/// Hierarchical subtree theme scope (cascading local theme override without global churn).
#[derive(Component, Debug, Clone)]
pub enum ThemeScope {
    /// Overrides descendants with a registered preset ID (e.g., `"midnight_glass"`).
    Preset(String),
    /// Overrides descendants with a concrete shared [`ThemeSpec`].
    Spec(Arc<ThemeSpec>),
}

/// Semantic surface fill role bound on a [`ThemedStyle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceRole {
    /// Outermost canvas.
    Canvas,
    /// Base surface.
    Surface,
    /// Recessed surface.
    SurfaceDim,
    /// Bright emphasized surface.
    SurfaceBright,
    /// Low-elevation container.
    ContainerLow,
    /// Standard card/panel container.
    Container,
    /// Elevated popover/modal container.
    ContainerHigh,
    /// Translucent glass tint fill.
    Glass,
    /// Sunken well fill (inputs, troughs).
    Sunken,
    /// High-contrast inverse fill (tooltips, toasts).
    Inverse,
    /// Primary solid accent.
    Primary,
    /// Soft primary tonal fill.
    PrimarySoft,
    /// Secondary solid accent.
    Secondary,
    /// Tertiary solid accent.
    Tertiary,
    /// Danger solid fill.
    Danger,
    /// Danger soft tonal fill.
    DangerSoft,
    /// Success soft fill.
    SuccessSoft,
    /// Warning soft fill.
    WarningSoft,
    /// Modal dimming scrim.
    Scrim,
    /// Transparent fill (receives state-layer tint on hover/press).
    Transparent,
}

/// Semantic border stroke role bound on a [`ThemedStyle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderRole {
    /// No border (`UiRect::ZERO`).
    None,
    /// Standard outline (automatically `0 px` when theme is borderless).
    Outline,
    /// Subtle hairline divider/container outline.
    OutlineSubtle,
    /// Primary accent border.
    Primary,
    /// Danger/error validation border.
    Danger,
    /// Directional specular rim gradient (glass catchlight).
    SpecularRim,
}

/// Semantic text/icon ink role bound on a [`ThemedStyle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InkRole {
    /// Primary text ink.
    OnSurface,
    /// Secondary muted ink.
    OnSurfaceMuted,
    /// Subtle placeholder/caption ink.
    OnSurfaceSubtle,
    /// Disabled ink.
    OnSurfaceDisabled,
    /// Inverse tooltip/toast ink.
    OnInverse,
    /// Ink on solid primary buttons.
    OnPrimary,
    /// Ink on soft primary chips/tabs.
    OnPrimarySoft,
    /// Ink on solid danger buttons.
    OnDanger,
    /// Primary accent ink (links, active labels).
    Accent,
    /// Success status ink.
    Success,
    /// Warning status ink.
    Warning,
    /// Danger status ink.
    Danger,
}

/// Semantic corner radius role bound on a [`ThemedStyle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadiusRole {
    /// Sharp `0`.
    None,
    /// Small radius.
    Sm,
    /// Medium control radius.
    Md,
    /// Large card radius.
    Lg,
    /// Extra-large modal/sheet radius.
    Xl,
    /// Full pill/circle.
    Full,
}

/// Marker indicating an entity is in the logical selected state (drives non-destructive state layer).
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UiSelected(pub bool);

/// Marker indicating an entity is logically disabled (applies disabled opacity & blocks input).
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UiDisabled(pub bool);

/// Multi-slot semantic style binding solving all visual aspects of a UI node on ONE entity.
#[derive(Component, Debug, Clone, Default)]
pub struct ThemedStyle {
    /// Surface fill role.
    pub surface: Option<SurfaceRole>,
    /// Border stroke or specular rim role.
    pub border: Option<BorderRole>,
    /// Text/icon ink role.
    pub ink: Option<InkRole>,
    /// Semantic typography scale & font slot role.
    pub text_role: Option<TextRole>,
    /// Elevation level `0..=5` (drives dual `BoxShadow`, optional `GlassSurface`, and rim).
    pub elevation: Option<u8>,
    /// Corner radius token role.
    pub radius: Option<RadiusRole>,
    /// Which corners receive `radius` (`All` for floating, `Top`/`Left`/`Right`/`None` for docked).
    pub corner_edges: vut_core::CornerEdges,
    /// When `true`, automatically composites hover/focus/press/selected state layers over `surface`.
    pub interactive_state_layer: bool,
    /// Forces strictly borderless rendering regardless of theme `border_mode`.
    pub force_borderless: bool,
}

impl ThemedStyle {
    /// Card/panel surface preset (`Container`, `OutlineSubtle`, `RadiusRole::Lg`, `elevation`).
    #[must_use]
    pub const fn card(elevation: u8) -> Self {
        Self {
            surface: Some(SurfaceRole::Container),
            border: Some(BorderRole::OutlineSubtle),
            ink: None,
            text_role: None,
            elevation: Some(elevation),
            radius: Some(RadiusRole::Lg),
            corner_edges: vut_core::CornerEdges::All,
            interactive_state_layer: false,
            force_borderless: false,
        }
    }

    /// Frosted/liquid glass surface preset (`Glass`, `SpecularRim`, `RadiusRole::Lg`, `elevation`).
    #[must_use]
    pub const fn glass(elevation: u8) -> Self {
        Self {
            surface: Some(SurfaceRole::Glass),
            border: Some(BorderRole::SpecularRim),
            ink: None,
            text_role: None,
            elevation: Some(elevation),
            radius: Some(RadiusRole::Lg),
            corner_edges: vut_core::CornerEdges::All,
            interactive_state_layer: false,
            force_borderless: false,
        }
    }

    /// Text label preset (`ink` + `text_role`).
    #[must_use]
    pub const fn text(role: TextRole, ink: InkRole) -> Self {
        Self {
            surface: None,
            border: None,
            ink: Some(ink),
            text_role: Some(role),
            elevation: None,
            radius: None,
            corner_edges: vut_core::CornerEdges::All,
            interactive_state_layer: false,
            force_borderless: false,
        }
    }

    /// Resolves `SurfaceRole` from `theme`.
    #[must_use]
    pub const fn resolve_surface(role: SurfaceRole, theme: &ThemeSpec) -> RgbaColor {
        let c = &theme.colors;
        match role {
            SurfaceRole::Canvas => c.canvas,
            SurfaceRole::Surface => c.surface,
            SurfaceRole::SurfaceDim => c.surface_dim,
            SurfaceRole::SurfaceBright => c.surface_bright,
            SurfaceRole::ContainerLow => c.surface_container_low,
            SurfaceRole::Container => c.surface_container,
            SurfaceRole::ContainerHigh => c.surface_container_high,
            SurfaceRole::Glass => c.surface_glass,
            SurfaceRole::Sunken => c.surface_sunken,
            SurfaceRole::Inverse => c.surface_inverse,
            SurfaceRole::Primary => c.primary.solid,
            SurfaceRole::PrimarySoft => c.primary.soft,
            SurfaceRole::Secondary => c.secondary.solid,
            SurfaceRole::Tertiary => c.tertiary.solid,
            SurfaceRole::Danger => c.danger.solid,
            SurfaceRole::DangerSoft => c.danger.soft,
            SurfaceRole::SuccessSoft => c.success.soft,
            SurfaceRole::WarningSoft => c.warning.soft,
            SurfaceRole::Scrim => c.scrim,
            SurfaceRole::Transparent => RgbaColor::TRANSPARENT,
        }
    }

    /// Resolves `InkRole` from `theme`.
    #[must_use]
    pub const fn resolve_ink(role: InkRole, theme: &ThemeSpec) -> RgbaColor {
        let c = &theme.colors;
        match role {
            InkRole::OnSurface => c.on_surface,
            InkRole::OnSurfaceMuted => c.on_surface_muted,
            InkRole::OnSurfaceSubtle => c.on_surface_subtle,
            InkRole::OnSurfaceDisabled => c.on_surface_disabled,
            InkRole::OnInverse => c.on_inverse,
            InkRole::OnPrimary => c.primary.on_solid,
            InkRole::OnPrimarySoft => c.primary.on_soft,
            InkRole::OnDanger => c.danger.on_solid,
            InkRole::Accent => c.primary.solid,
            InkRole::Success => c.success.solid,
            InkRole::Warning => c.warning.solid,
            InkRole::Danger => c.danger.solid,
        }
    }

    /// Resolves `RadiusRole` in `rem`.
    #[must_use]
    pub const fn resolve_radius_rem(role: RadiusRole, theme: &ThemeSpec) -> f32 {
        match role {
            RadiusRole::None => theme.radius.none,
            RadiusRole::Sm => theme.radius.sm,
            RadiusRole::Md => theme.radius.md,
            RadiusRole::Lg => theme.radius.lg,
            RadiusRole::Xl => theme.radius.xl,
            RadiusRole::Full => theme.radius.full,
        }
    }
}

/// Cached top-down inherited theme scope slot ID (`0` = global [`ActiveTheme`], `1..` = index
/// into [`ThemeScopeTable`]).
///
/// Propagated automatically by [`propagate_inherited_theme_scopes`] before
/// [`sync_themed_styles_system`] so styled entities resolve their scoped theme in `O(1)` without
/// per-entity `ChildOf` ancestor walks.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InheritedThemeScope(pub u16);

/// Indexed lookup table mapping non-zero [`InheritedThemeScope`] IDs (`1..=len`) to live [`ThemeSpec`]s.
#[derive(Resource, Debug, Default, Clone)]
pub struct ThemeScopeTable {
    pub(crate) scopes: Vec<Arc<ThemeSpec>>,
}

impl ThemeScopeTable {
    /// Resolves `scope_id` (`0` = global `fallback`, `1..` = indexed scope) in `O(1)`.
    #[inline]
    #[must_use]
    pub fn resolve<'a>(&'a self, scope_id: u16, fallback: &'a ThemeSpec) -> &'a ThemeSpec {
        if scope_id == 0 {
            return fallback;
        }
        self.scopes
            .get(usize::from(scope_id - 1))
            .map_or(fallback, Arc::as_ref)
    }

    /// Returns the number of active resolved scopes in this table.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.scopes.len()
    }

    /// Returns `true` when no [`ThemeScope`] subtrees are active.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.scopes.is_empty()
    }
}

/// Resolves an entity's theme in `O(1)` via its cached [`InheritedThemeScope`] and [`ThemeScopeTable`].
#[inline]
#[must_use]
pub fn resolve_entity_theme_fast<'a>(
    inherited: Option<&InheritedThemeScope>,
    global: &'a ThemeSpec,
    table: &'a ThemeScopeTable,
) -> &'a ThemeSpec {
    match inherited {
        Some(scope) if scope.0 != 0 => table.resolve(scope.0, global),
        _ => global,
    }
}

fn propagate_scope_subtree(
    root: Entity,
    slot_id: u16,
    children_q: &Query<'_, '_, &Children>,
    scopes_q: &Query<'_, '_, &ThemeScope>,
    inherited_q: &Query<'_, '_, &InheritedThemeScope>,
    stack: &mut Vec<Entity>,
    commands: &mut Commands<'_, '_>,
) {
    stack.clear();
    if let Ok(children) = children_q.get(root) {
        stack.extend(children.iter());
    }
    while let Some(child) = stack.pop() {
        // Nested ThemeScope starts its own subtree propagation pass.
        if scopes_q.contains(child) {
            continue;
        }
        if !inherited_q.get(child).is_ok_and(|cur| cur.0 == slot_id) {
            commands.entity(child).insert(InheritedThemeScope(slot_id));
        }
        if let Ok(grand_children) = children_q.get(child) {
            stack.extend(grand_children.iter());
        }
    }
}

type ChangedScopesQuery<'w, 's> = Query<'w, 's, (), Or<(Added<ThemeScope>, Changed<ThemeScope>)>>;

/// Bundled ECS parameters for [`propagate_inherited_theme_scopes`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct ScopePropagationParams<'w, 's> {
    active: Res<'w, ActiveTheme>,
    registry: Res<'w, ThemeRegistryRes>,
    table: ResMut<'w, ThemeScopeTable>,
    all_scopes: Query<'w, 's, (Entity, &'static ThemeScope)>,
    changed_scopes: ChangedScopesQuery<'w, 's>,
    removed_scopes: RemovedComponents<'w, 's, ThemeScope>,
    added_children: Query<'w, 's, (), Added<ChildOf>>,
    children_q: Query<'w, 's, &'static Children>,
    scopes_lookup: Query<'w, 's, &'static ThemeScope>,
    inherited_q: Query<'w, 's, &'static InheritedThemeScope>,
    traversal_stack: Local<'s, Vec<Entity>>,
}

impl core::fmt::Debug for ScopePropagationParams<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ScopePropagationParams")
            .finish_non_exhaustive()
    }
}

/// Top-down `PostUpdate` system rebuilding [`ThemeScopeTable`] and propagating [`InheritedThemeScope`]
/// into scoped subtrees whenever scopes or hierarchy topology change (`O(1)` idle when no scopes exist).
pub fn propagate_inherited_theme_scopes(
    mut p: ScopePropagationParams<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let any_removed = p.removed_scopes.read().next().is_some();
    if p.all_scopes.is_empty() {
        if !p.table.scopes.is_empty() || any_removed {
            p.table.scopes.clear();
        }
        return;
    }

    let dirty = any_removed
        || !p.changed_scopes.is_empty()
        || !p.added_children.is_empty()
        || p.registry.is_changed()
        || p.active.is_changed()
        || p.table.scopes.is_empty();
    if !dirty {
        return;
    }

    p.table.scopes.clear();
    let mut ordered_scopes: Vec<(Entity, &ThemeScope)> = p.all_scopes.iter().collect();
    ordered_scopes.sort_by_key(|(ent, _)| ent.to_bits());

    for (scope_ent, scope) in ordered_scopes {
        let Ok(slot_idx) = u16::try_from(p.table.scopes.len().saturating_add(1)) else {
            tracing::warn!(
                "ThemeScopeTable exceeded u16::MAX active scopes; skipping excess scope"
            );
            break;
        };
        let resolved_arc = match scope {
            ThemeScope::Spec(arc) => Arc::clone(arc),
            ThemeScope::Preset(id) => p
                .registry
                .0
                .get(id)
                .map_or_else(|| Arc::clone(&p.active.0), |s| Arc::new(s.clone())),
        };
        p.table.scopes.push(resolved_arc);
        if !p
            .inherited_q
            .get(scope_ent)
            .is_ok_and(|cur| cur.0 == slot_idx)
        {
            commands
                .entity(scope_ent)
                .insert(InheritedThemeScope(slot_idx));
        }
        propagate_scope_subtree(
            scope_ent,
            slot_idx,
            &p.children_q,
            &p.scopes_lookup,
            &p.inherited_q,
            &mut p.traversal_stack,
            &mut commands,
        );
    }
}

/// Walks `ChildOf` ancestors to find the nearest enclosing [`ThemeScope`], falling back to `global`.
#[must_use]
pub fn resolve_entity_theme<'a>(
    entity: Entity,
    global: &'a ThemeSpec,
    registry: &'a ThemeRegistry,
    parents: &Query<'_, '_, &ChildOf>,
    scopes: &'a Query<'_, '_, &ThemeScope>,
) -> &'a ThemeSpec {
    if scopes.is_empty() {
        return global;
    }
    let mut cur = Some(entity);
    let mut hops = 0_u8;
    while let Some(e) = cur {
        if let Ok(scope) = scopes.get(e) {
            return match scope {
                ThemeScope::Spec(arc) => arc.as_ref(),
                ThemeScope::Preset(id) => registry.get(id).unwrap_or(global),
            };
        }
        hops = hops.saturating_add(1);
        if hops > 48 {
            break;
        }
        cur = parents.get(e).map_or(None, |p| Some(p.0));
    }
    global
}

/// Bundled theme-source inputs for [`sync_active_theme_sources`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct ThemeSourceInputs<'w, 's> {
    select_ids: MessageReader<'w, 's, SelectThemeId>,
    set_specs: MessageReader<'w, 's, SetActiveTheme>,
    asset_events: MessageReader<'w, 's, AssetEvent<ThemeManifestAsset>>,
    asset_binding: Option<Res<'w, ThemeAssetBinding>>,
    manifest_assets: Option<Res<'w, Assets<ThemeManifestAsset>>>,
    asset_server: Option<Res<'w, AssetServer>>,
    mood_blend: Option<Res<'w, super::MoodThemeBlend>>,
}

impl core::fmt::Debug for ThemeSourceInputs<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ThemeSourceInputs").finish_non_exhaustive()
    }
}

/// Processes theme switches, continuous blends, and hot-reloaded external theme assets.
pub fn sync_active_theme_sources(
    mut inputs: ThemeSourceInputs<'_, '_>,
    mut registry: ResMut<'_, ThemeRegistryRes>,
    mut blender: ResMut<'_, ThemeBlenderRes>,
    mut active: ResMut<'_, ActiveTheme>,
    mut legacy_tokens: ResMut<'_, ThemeTokens>,
    mut fonts: ResMut<'_, ThemeFonts>,
) {
    if inputs.asset_events.is_empty()
        && inputs.select_ids.is_empty()
        && inputs.set_specs.is_empty()
        && !blender.is_changed()
        && !active.is_added()
    {
        return;
    }

    let mut next_spec: Option<ThemeSpec> = None;

    if let (Some(binding), Some(assets)) = (
        inputs.asset_binding.as_deref(),
        inputs.manifest_assets.as_deref(),
    ) && let Some(ref handle) = binding.handle
    {
        for ev in inputs.asset_events.read() {
            let changed_id = match ev {
                AssetEvent::Added { id } | AssetEvent::Modified { id } => Some(*id),
                _ => None,
            };
            if changed_id == Some(handle.id())
                && let Some(loaded) = assets.get(handle)
            {
                match loaded.manifest.to_json_pretty() {
                    Ok(json_str) => {
                        let mut reg_clone = registry.0.clone();
                        match reg_clone.register_from_str(&json_str, ThemeFormat::Json) {
                            Ok(resolved) => {
                                let spec = resolved.clone();
                                registry.0 = reg_clone;
                                next_spec = Some(spec);
                            }
                            Err(err) => {
                                tracing::warn!("Failed to resolve hot-reloaded theme asset: {err}");
                            }
                        }
                    }
                    Err(err) => {
                        tracing::warn!("Failed to serialize hot-reloaded theme manifest: {err}");
                    }
                }
            }
        }
    }

    for msg in inputs.select_ids.read() {
        if let Some(found) = registry.0.get(&msg.0) {
            next_spec = Some(found.clone());
        } else {
            tracing::warn!("Unknown theme ID requested: '{}'", msg.0);
        }
    }

    for msg in inputs.set_specs.read() {
        registry.0.register_spec(msg.0.clone());
        next_spec = Some(msg.0.clone());
    }

    if next_spec.is_none()
        && blender.is_changed()
        && let Some(blended) = blender.0.evaluate_if_changed()
    {
        next_spec = Some(blended);
    }

    if let Some(spec) = next_spec {
        if !active.spec().typography.fonts_equal(&spec.typography) {
            let mut next_fonts = ThemeFonts::default();
            next_fonts.sync_from_theme(&spec, inputs.asset_server.as_deref());
            if *fonts.as_ref() != next_fonts {
                *fonts = next_fonts;
            }
        }
        *legacy_tokens = theme_spec_to_legacy_tokens(&spec);
        active.0 = Arc::new(spec);
    } else if active.is_added() {
        let mut next_fonts = ThemeFonts::default();
        next_fonts.sync_from_theme(active.spec(), inputs.asset_server.as_deref());
        if *fonts.as_ref() != next_fonts {
            *fonts = next_fonts;
        }
        if !inputs.mood_blend.as_deref().is_some_and(|m| m.enabled) {
            *legacy_tokens = theme_spec_to_legacy_tokens(active.spec());
        }
    }
}
