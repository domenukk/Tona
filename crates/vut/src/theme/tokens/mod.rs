use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use super::colors::ThemedColor;

/// Theme tokens component.
#[derive(Resource, Clone, Debug, Reflect, Serialize, Deserialize)]
pub struct ThemeTokens {
    /// Surface.
    pub surface: Color,
    /// Surface dim.
    pub surface_dim: Color,
    /// Surface bright.
    pub surface_bright: Color,
    /// Surface container.
    pub surface_container: Color,
    /// Surface container high.
    pub surface_container_high: Color,

    /// On surface.
    pub on_surface: Color,
    /// On surface variant.
    pub on_surface_variant: Color,

    /// Primary.
    pub primary: Color,
    /// On primary.
    pub on_primary: Color,
    /// Primary container.
    pub primary_container: Color,
    /// On primary container.
    pub on_primary_container: Color,

    /// Secondary.
    pub secondary: Color,
    /// On secondary.
    pub on_secondary: Color,

    /// Tertiary.
    pub tertiary: Color,
    /// On tertiary.
    pub on_tertiary: Color,

    /// Error.
    pub error: Color,
    /// On error.
    pub on_error: Color,
    /// Success.
    pub success: Color,
    /// Warning.
    pub warning: Color,

    /// Outline.
    pub outline: Color,
    /// Outline variant.
    pub outline_variant: Color,
    /// Focus ring.
    pub focus_ring: Color,
    /// Scrim.
    pub scrim: Color,

    /// Font size xs.
    pub font_size_xs: f32,
    /// Font size sm.
    pub font_size_sm: f32,
    /// Font size md.
    pub font_size_md: f32,
    /// Font size lg.
    pub font_size_lg: f32,
    /// Font size xl.
    pub font_size_xl: f32,
    /// Font size 2xl.
    pub font_size_2xl: f32,

    /// Spacing xs.
    pub spacing_xs: f32,
    /// Spacing sm.
    pub spacing_sm: f32,
    /// Spacing md.
    pub spacing_md: f32,
    /// Spacing lg.
    pub spacing_lg: f32,
    /// Spacing xl.
    pub spacing_xl: f32,
    /// Spacing 2xl.
    pub spacing_2xl: f32,

    /// Adius none.
    pub radius_none: f32,
    /// Adius sm.
    pub radius_sm: f32,
    /// Adius md.
    pub radius_md: f32,
    /// Adius lg.
    pub radius_lg: f32,
    /// Adius full.
    pub radius_full: f32,

    /// Duration instant.
    pub duration_instant: f32,
    /// Duration fast.
    pub duration_fast: f32,
    /// Duration normal.
    pub duration_normal: f32,
    /// Duration slow.
    pub duration_slow: f32,

    /// Shadow sm.
    pub shadow_sm: f32,
    /// Shadow md.
    pub shadow_md: f32,
    /// Shadow lg.
    pub shadow_lg: f32,

    /// Default border stroke thickness in logical pixels (`0.0` enforces strictly borderless UI).
    #[serde(default = "default_outline_width")]
    pub outline_width: f32,
}

const fn default_outline_width() -> f32 {
    1.0
}

#[inline]
const fn sanitize_unit_t(t: f32) -> f32 {
    if !t.is_finite() || t <= 0.0 {
        0.0
    } else if t >= 1.0 {
        1.0
    } else {
        t
    }
}

#[inline]
const fn lerp_scalar(a: f32, b: f32, t: f32) -> f32 {
    let sa = if a.is_finite() { a } else { 0.0 };
    let sb = if b.is_finite() { b } else { sa };
    sa + (sb - sa) * t
}

#[inline]
fn lerp_color_linear(a: Color, b: Color, t: f32) -> Color {
    let la = a.to_linear();
    let lb = b.to_linear();
    Color::from(LinearRgba::new(
        lerp_scalar(la.red, lb.red, t).max(0.0),
        lerp_scalar(la.green, lb.green, t).max(0.0),
        lerp_scalar(la.blue, lb.blue, t).max(0.0),
        lerp_scalar(la.alpha, lb.alpha, t).clamp(0.0, 1.0),
    ))
}

/// Returns OpenType `tnum` ([`bevy::text::FontFeatureTag::TABULAR_FIGURES`]) font features so
/// dynamic numeric readouts (speed, cash, ammo, coordinates, sliders) never jitter in width.
#[must_use]
pub fn tabular_font_features() -> bevy::text::FontFeatures {
    bevy::text::FontFeatures::builder()
        .enable(bevy::text::FontFeatureTag::TABULAR_FIGURES)
        .build()
}

/// Builds a [`TextFont`] configured with tabular lining figures and a finite minimum size.
#[must_use]
pub fn tabular_text_font(font_size_px: f32) -> TextFont {
    let safe_px = if font_size_px.is_finite() {
        font_size_px.max(6.0)
    } else {
        12.0
    };
    TextFont {
        font_size: FontSize::Px(safe_px),
        font_features: tabular_font_features(),
        ..default()
    }
}

/// Base metrics.
#[must_use]
pub const fn base_metrics() -> ThemeTokens {
    ThemeTokens {
        surface: Color::BLACK,
        surface_dim: Color::BLACK,
        surface_bright: Color::BLACK,
        surface_container: Color::BLACK,
        surface_container_high: Color::BLACK,
        on_surface: Color::WHITE,
        on_surface_variant: Color::WHITE,
        primary: Color::WHITE,
        on_primary: Color::BLACK,
        primary_container: Color::BLACK,
        on_primary_container: Color::WHITE,
        secondary: Color::WHITE,
        on_secondary: Color::BLACK,
        tertiary: Color::WHITE,
        on_tertiary: Color::BLACK,
        error: Color::WHITE,
        on_error: Color::BLACK,
        success: Color::WHITE,
        warning: Color::WHITE,
        outline: Color::WHITE,
        outline_variant: Color::WHITE,
        focus_ring: Color::WHITE,
        scrim: Color::BLACK,

        font_size_xs: 10.0,
        font_size_sm: 12.0,
        font_size_md: 14.0,
        font_size_lg: 18.0,
        font_size_xl: 24.0,
        font_size_2xl: 32.0,

        spacing_xs: 2.0,
        spacing_sm: 4.0,
        spacing_md: 8.0,
        spacing_lg: 16.0,
        spacing_xl: 24.0,
        spacing_2xl: 32.0,

        radius_none: 0.0,
        radius_sm: 4.0,
        radius_md: 8.0,
        radius_lg: 16.0,
        radius_full: 9999.0,

        duration_instant: 0.05,
        duration_fast: 0.15,
        duration_normal: 0.3,
        duration_slow: 0.5,

        shadow_sm: 2.0,
        shadow_md: 4.0,
        shadow_lg: 8.0,

        outline_width: 1.0,
    }
}

impl Default for ThemeTokens {
    fn default() -> Self {
        Self::tactile_studio()
    }
}

impl ThemeTokens {
    /// Tactile studio.
    #[must_use]
    pub const fn tactile_studio() -> Self {
        let mut t = base_metrics();
        t.surface = Color::srgb(0.09, 0.09, 0.10);
        t.surface_dim = Color::srgb(0.08, 0.08, 0.08);
        t.surface_bright = Color::srgb(0.20, 0.20, 0.20);
        t.surface_container = Color::srgb(0.16, 0.16, 0.16);
        t.surface_container_high = Color::srgb(0.22, 0.22, 0.22);
        t.on_surface = Color::srgb(0.95, 0.95, 0.95);
        t.on_surface_variant = Color::srgb(0.65, 0.65, 0.65);
        t.primary = Color::srgb(1.0, 0.45, 0.05);
        t.on_primary = Color::srgb(0.06, 0.06, 0.06);
        t.primary_container = Color::srgb(0.35, 0.15, 0.0);
        t.on_primary_container = Color::srgb(1.0, 0.7, 0.4);
        t.secondary = Color::srgb(0.0, 0.85, 1.0);
        t.on_secondary = Color::srgb(0.06, 0.06, 0.06);
        t.tertiary = Color::srgb(0.6, 1.0, 0.0);
        t.on_tertiary = Color::srgb(0.06, 0.06, 0.06);
        t.error = Color::srgb(1.0, 0.2, 0.2);
        t.on_error = Color::srgb(0.06, 0.06, 0.06);
        t.success = Color::srgb(0.4, 0.9, 0.3);
        t.warning = Color::srgb(1.0, 0.75, 0.0);
        t.outline = Color::srgb(0.35, 0.35, 0.35);
        t.outline_variant = Color::srgb(0.25, 0.25, 0.25);
        t.focus_ring = Color::srgb(0.0, 0.8, 1.0);
        t.scrim = Color::srgba(0.0, 0.0, 0.0, 0.6);
        t
    }

    /// Dark modern.
    #[must_use]
    pub const fn dark_modern() -> Self {
        let mut t = base_metrics();
        t.surface = Color::srgb(0.11, 0.12, 0.14);
        t.surface_dim = Color::srgb(0.07, 0.08, 0.10);
        t.surface_bright = Color::srgb(0.17, 0.19, 0.22);
        t.surface_container = Color::srgb(0.14, 0.15, 0.18);
        t.surface_container_high = Color::srgb(0.19, 0.21, 0.25);
        t.on_surface = Color::srgb(0.90, 0.91, 0.93);
        t.on_surface_variant = Color::srgb(0.60, 0.63, 0.68);
        t.primary = Color::srgb(0.25, 0.55, 1.0);
        t.on_primary = Color::WHITE;
        t.primary_container = Color::srgb(0.12, 0.25, 0.50);
        t.on_primary_container = Color::srgb(0.65, 0.80, 1.0);
        t.secondary = Color::srgb(0.20, 0.78, 0.75);
        t.on_secondary = Color::srgb(0.05, 0.05, 0.05);
        t.tertiary = Color::srgb(0.70, 0.55, 0.95);
        t.on_tertiary = Color::WHITE;
        t.error = Color::srgb(0.95, 0.30, 0.35);
        t.on_error = Color::WHITE;
        t.success = Color::srgb(0.30, 0.85, 0.45);
        t.warning = Color::srgb(1.0, 0.78, 0.20);
        t.outline = Color::srgb(0.30, 0.33, 0.38);
        t.outline_variant = Color::srgb(0.22, 0.24, 0.28);
        t.focus_ring = Color::srgb(0.25, 0.55, 1.0);
        t.scrim = Color::srgba(0.0, 0.0, 0.05, 0.65);
        t
    }

    /// Light.
    #[must_use]
    pub const fn light() -> Self {
        let mut t = base_metrics();
        t.surface = Color::srgb(0.98, 0.97, 0.96);
        t.surface_dim = Color::srgb(0.92, 0.91, 0.90);
        t.surface_bright = Color::WHITE;
        t.surface_container = Color::srgb(0.95, 0.94, 0.93);
        t.surface_container_high = Color::srgb(0.90, 0.89, 0.88);
        t.on_surface = Color::srgb(0.10, 0.10, 0.12);
        t.on_surface_variant = Color::srgb(0.40, 0.40, 0.44);
        t.primary = Color::srgb(0.25, 0.30, 0.85);
        t.on_primary = Color::WHITE;
        t.primary_container = Color::srgb(0.88, 0.88, 1.0);
        t.on_primary_container = Color::srgb(0.15, 0.15, 0.55);
        t.secondary = Color::srgb(0.85, 0.25, 0.45);
        t.on_secondary = Color::WHITE;
        t.tertiary = Color::srgb(0.80, 0.60, 0.0);
        t.on_tertiary = Color::srgb(0.12, 0.10, 0.05);
        t.error = Color::srgb(0.80, 0.15, 0.15);
        t.on_error = Color::WHITE;
        t.success = Color::srgb(0.15, 0.60, 0.25);
        t.warning = Color::srgb(0.85, 0.55, 0.0);
        t.outline = Color::srgb(0.70, 0.70, 0.72);
        t.outline_variant = Color::srgb(0.82, 0.82, 0.84);
        t.focus_ring = Color::srgb(0.25, 0.30, 0.85);
        t.scrim = Color::srgba(0.0, 0.0, 0.0, 0.35);
        t
    }

    /// High contrast.
    #[must_use]
    pub const fn high_contrast() -> Self {
        let mut t = base_metrics();
        t.surface = Color::BLACK;
        t.surface_dim = Color::BLACK;
        t.surface_bright = Color::srgb(0.15, 0.15, 0.15);
        t.surface_container = Color::srgb(0.08, 0.08, 0.08);
        t.surface_container_high = Color::srgb(0.18, 0.18, 0.18);
        t.on_surface = Color::WHITE;
        t.on_surface_variant = Color::srgb(0.85, 0.85, 0.85);
        t.primary = Color::srgb(1.0, 0.95, 0.0);
        t.on_primary = Color::BLACK;
        t.primary_container = Color::srgb(0.40, 0.38, 0.0);
        t.on_primary_container = Color::srgb(1.0, 0.98, 0.60);
        t.secondary = Color::srgb(0.0, 1.0, 1.0);
        t.on_secondary = Color::BLACK;
        t.tertiary = Color::srgb(1.0, 0.0, 1.0);
        t.on_tertiary = Color::BLACK;
        t.error = Color::srgb(1.0, 0.30, 0.30);
        t.on_error = Color::BLACK;
        t.success = Color::srgb(0.0, 1.0, 0.0);
        t.warning = Color::srgb(1.0, 0.85, 0.0);
        t.outline = Color::WHITE;
        t.outline_variant = Color::srgb(0.70, 0.70, 0.70);
        t.focus_ring = Color::srgb(1.0, 0.95, 0.0);
        t.scrim = Color::srgba(0.0, 0.0, 0.0, 0.85);
        t
    }

    /// Midnight.
    #[must_use]
    pub const fn midnight() -> Self {
        let mut t = base_metrics();
        t.surface = Color::srgb(0.08, 0.06, 0.14);
        t.surface_dim = Color::srgb(0.05, 0.04, 0.10);
        t.surface_bright = Color::srgb(0.14, 0.12, 0.22);
        t.surface_container = Color::srgb(0.11, 0.09, 0.18);
        t.surface_container_high = Color::srgb(0.17, 0.15, 0.26);
        t.on_surface = Color::srgb(0.90, 0.88, 0.96);
        t.on_surface_variant = Color::srgb(0.60, 0.56, 0.70);
        t.primary = Color::srgb(0.65, 0.35, 1.0);
        t.on_primary = Color::WHITE;
        t.primary_container = Color::srgb(0.30, 0.15, 0.55);
        t.on_primary_container = Color::srgb(0.85, 0.70, 1.0);
        t.secondary = Color::srgb(1.0, 0.2, 0.6);
        t.on_secondary = Color::WHITE;
        t.tertiary = Color::srgb(0.0, 0.8, 0.9);
        t.on_tertiary = Color::srgb(0.05, 0.05, 0.1);
        t.error = Color::srgb(1.0, 0.3, 0.4);
        t.on_error = Color::WHITE;
        t.success = Color::srgb(0.2, 0.9, 0.5);
        t.warning = Color::srgb(1.0, 0.8, 0.1);
        t.outline = Color::srgb(0.25, 0.2, 0.4);
        t.outline_variant = Color::srgb(0.18, 0.15, 0.3);
        t.focus_ring = Color::srgb(0.65, 0.35, 1.0);
        t.scrim = Color::srgba(0.0, 0.0, 0.0, 0.7);
        t
    }

    /// Safety orange.
    #[must_use]
    pub const fn safety_orange() -> Self {
        Self::tactile_studio()
    }

    /// Midnight studio.
    #[must_use]
    pub const fn midnight_studio() -> Self {
        Self::midnight()
    }

    /// Field grey.
    #[must_use]
    pub const fn field_grey() -> Self {
        let mut t = base_metrics();
        t.surface = Color::srgb(0.20, 0.21, 0.20);
        t.surface_dim = Color::srgb(0.16, 0.17, 0.16);
        t.surface_bright = Color::srgb(0.26, 0.27, 0.26);
        t.surface_container = Color::srgb(0.23, 0.24, 0.23);
        t.surface_container_high = Color::srgb(0.28, 0.29, 0.28);
        t.on_surface = Color::srgb(0.92, 0.93, 0.92);
        t.on_surface_variant = Color::srgb(0.65, 0.67, 0.65);
        t.primary = Color::srgb(0.95, 0.45, 0.15);
        t.on_primary = Color::srgb(0.1, 0.1, 0.1);
        t.primary_container = Color::srgb(0.4, 0.2, 0.1);
        t.on_primary_container = Color::srgb(0.95, 0.7, 0.5);
        t.secondary = Color::srgb(0.75, 0.77, 0.70);
        t.on_secondary = Color::srgb(0.1, 0.1, 0.1);
        t.tertiary = Color::srgb(0.4, 0.7, 0.75);
        t.on_tertiary = Color::srgb(0.1, 0.1, 0.1);
        t.error = Color::srgb(0.9, 0.3, 0.3);
        t.on_error = Color::WHITE;
        t.success = Color::srgb(0.4, 0.8, 0.4);
        t.warning = Color::srgb(0.9, 0.7, 0.2);
        t.outline = Color::srgb(0.4, 0.42, 0.4);
        t.outline_variant = Color::srgb(0.3, 0.32, 0.3);
        t.focus_ring = Color::srgb(0.95, 0.45, 0.15);
        t.scrim = Color::srgba(0.05, 0.06, 0.05, 0.7);
        t
    }

    /// Synthwave.
    #[must_use]
    pub const fn synthwave() -> Self {
        let mut t = base_metrics();
        t.surface = Color::srgb(0.05, 0.05, 0.15);
        t.surface_dim = Color::srgb(0.03, 0.03, 0.10);
        t.surface_bright = Color::srgb(0.1, 0.1, 0.25);
        t.surface_container = Color::srgb(0.08, 0.08, 0.20);
        t.surface_container_high = Color::srgb(0.12, 0.12, 0.28);
        t.on_surface = Color::srgb(0.95, 0.85, 0.95);
        t.on_surface_variant = Color::srgb(0.70, 0.60, 0.70);
        t.primary = Color::srgb(1.0, 0.0, 0.5);
        t.on_primary = Color::WHITE;
        t.primary_container = Color::srgb(0.5, 0.0, 0.25);
        t.on_primary_container = Color::srgb(1.0, 0.5, 0.8);
        t.secondary = Color::srgb(0.0, 1.0, 1.0);
        t.on_secondary = Color::BLACK;
        t.tertiary = Color::srgb(1.0, 0.9, 0.0);
        t.on_tertiary = Color::BLACK;
        t.error = Color::srgb(1.0, 0.2, 0.2);
        t.on_error = Color::WHITE;
        t.success = Color::srgb(0.2, 1.0, 0.2);
        t.warning = Color::srgb(1.0, 0.5, 0.0);
        t.outline = Color::srgb(0.5, 0.0, 0.5);
        t.outline_variant = Color::srgb(0.3, 0.0, 0.3);
        t.focus_ring = Color::srgb(1.0, 0.0, 0.5);
        t.scrim = Color::srgba(0.0, 0.0, 0.1, 0.7);
        t
    }

    /// Forest.
    #[must_use]
    pub const fn forest() -> Self {
        let mut t = base_metrics();
        t.surface = Color::srgb(0.10, 0.12, 0.08);
        t.surface_dim = Color::srgb(0.07, 0.08, 0.05);
        t.surface_bright = Color::srgb(0.16, 0.19, 0.13);
        t.surface_container = Color::srgb(0.13, 0.15, 0.10);
        t.surface_container_high = Color::srgb(0.20, 0.23, 0.16);
        t.on_surface = Color::srgb(0.90, 0.92, 0.86);
        t.on_surface_variant = Color::srgb(0.60, 0.64, 0.55);
        t.primary = Color::srgb(0.30, 0.75, 0.35);
        t.on_primary = Color::srgb(0.05, 0.05, 0.03);
        t.primary_container = Color::srgb(0.14, 0.35, 0.15);
        t.on_primary_container = Color::srgb(0.65, 0.90, 0.65);
        t.secondary = Color::srgb(0.85, 0.65, 0.25);
        t.on_secondary = Color::srgb(0.10, 0.08, 0.02);
        t.tertiary = Color::srgb(0.40, 0.72, 0.92);
        t.on_tertiary = Color::srgb(0.05, 0.05, 0.08);
        t.error = Color::srgb(0.90, 0.25, 0.20);
        t.on_error = Color::WHITE;
        t.success = Color::srgb(0.35, 0.85, 0.40);
        t.warning = Color::srgb(0.95, 0.70, 0.10);
        t.outline = Color::srgb(0.35, 0.38, 0.30);
        t.outline_variant = Color::srgb(0.25, 0.28, 0.20);
        t.focus_ring = Color::srgb(0.30, 0.75, 0.35);
        t.scrim = Color::srgba(0.03, 0.05, 0.02, 0.65);
        t
    }

    /// Precision anodized studio light theme (brand-free hardware drafting palette).
    #[must_use]
    pub const fn anodized_studio() -> Self {
        let mut t = base_metrics();
        t.surface = Color::srgb(0.843, 0.847, 0.835);
        t.surface_dim = Color::srgb(0.780, 0.786, 0.772);
        t.surface_bright = Color::srgb(0.949, 0.949, 0.937);
        t.surface_container = Color::srgb(0.918, 0.920, 0.908);
        t.surface_container_high = Color::srgb(0.965, 0.965, 0.955);
        t.on_surface = Color::srgb(0.082, 0.090, 0.106);
        t.on_surface_variant = Color::srgb(0.345, 0.360, 0.380);
        t.primary = Color::srgb(0.94, 0.36, 0.10);
        t.on_primary = Color::WHITE;
        t.primary_container = Color::srgb(0.98, 0.86, 0.78);
        t.on_primary_container = Color::srgb(0.32, 0.10, 0.02);
        t.secondary = Color::srgb(0.08, 0.62, 0.74);
        t.on_secondary = Color::WHITE;
        t.tertiary = Color::srgb(0.18, 0.68, 0.50);
        t.on_tertiary = Color::WHITE;
        t.error = Color::srgb(0.86, 0.20, 0.18);
        t.on_error = Color::WHITE;
        t.success = Color::srgb(0.16, 0.66, 0.42);
        t.warning = Color::srgb(0.90, 0.62, 0.10);
        t.outline = Color::srgba(0.08, 0.09, 0.11, 0.14);
        t.outline_variant = Color::srgba(0.08, 0.09, 0.11, 0.08);
        t.focus_ring = Color::srgb(0.94, 0.36, 0.10);
        t.scrim = Color::srgba(0.04, 0.05, 0.07, 0.48);
        t.outline_width = 0.0;
        t
    }

    /// Strictly borderless sunlit coastal alabaster palette for bright midday gameplay HUDs/menus.
    #[must_use]
    pub const fn coastal_daylight() -> Self {
        let mut t = base_metrics();
        t.surface = Color::srgba(0.95, 0.93, 0.89, 0.86);
        t.surface_dim = Color::srgba(0.88, 0.85, 0.80, 0.78);
        t.surface_bright = Color::srgba(0.99, 0.98, 0.95, 0.92);
        t.surface_container = Color::srgba(0.92, 0.89, 0.84, 0.82);
        t.surface_container_high = Color::srgba(0.86, 0.82, 0.76, 0.88);
        t.on_surface = Color::srgba(0.11, 0.10, 0.09, 0.98);
        t.on_surface_variant = Color::srgba(0.32, 0.29, 0.25, 0.90);
        t.primary = Color::srgba(0.84, 0.46, 0.14, 0.96);
        t.on_primary = Color::srgba(0.99, 0.98, 0.96, 0.98);
        t.primary_container = Color::srgba(0.92, 0.66, 0.28, 0.30);
        t.on_primary_container = Color::srgba(0.16, 0.11, 0.06, 0.98);
        t.secondary = Color::srgba(0.08, 0.52, 0.60, 0.96);
        t.on_secondary = Color::srgba(0.98, 0.99, 0.99, 0.98);
        t.tertiary = Color::srgba(0.16, 0.62, 0.44, 0.96);
        t.on_tertiary = Color::WHITE;
        t.error = Color::srgba(0.84, 0.24, 0.18, 0.98);
        t.on_error = Color::WHITE;
        t.success = Color::srgba(0.15, 0.62, 0.40, 0.98);
        t.warning = Color::srgba(0.88, 0.52, 0.12, 0.98);
        t.outline = Color::NONE;
        t.outline_variant = Color::NONE;
        t.focus_ring = Color::srgba(0.88, 0.54, 0.18, 0.34);
        t.scrim = Color::srgba(0.08, 0.07, 0.06, 0.42);
        t.radius_sm = 6.0;
        t.radius_md = 10.0;
        t.radius_lg = 14.0;
        t.outline_width = 0.0;
        t
    }

    /// Strictly borderless warm Golden Hour coastal espresso & sunlit-gold game UI palette.
    #[must_use]
    pub const fn coastal_golden_hour() -> Self {
        let mut t = base_metrics();
        t.surface = Color::srgba(0.080, 0.070, 0.060, 0.84);
        t.surface_dim = Color::srgba(0.086, 0.078, 0.071, 0.56);
        t.surface_bright = Color::srgba(0.200, 0.175, 0.145, 0.82);
        t.surface_container = Color::srgba(0.160, 0.140, 0.120, 0.78);
        t.surface_container_high = Color::srgba(0.220, 0.190, 0.155, 0.84);
        t.on_surface = Color::srgba(0.98, 0.96, 0.93, 0.98);
        t.on_surface_variant = Color::srgba(0.92, 0.84, 0.72, 0.90);
        t.primary = Color::srgba(0.95, 0.78, 0.42, 0.96);
        t.on_primary = Color::srgba(0.08, 0.07, 0.06, 0.98);
        t.primary_container = Color::srgba(0.95, 0.76, 0.44, 0.34);
        t.on_primary_container = Color::srgba(0.99, 0.96, 0.90, 0.98);
        t.secondary = Color::srgba(0.34, 0.76, 0.88, 0.96);
        t.on_secondary = Color::srgba(0.06, 0.08, 0.10, 0.98);
        t.tertiary = Color::srgba(0.32, 0.84, 0.58, 0.98);
        t.on_tertiary = Color::srgba(0.05, 0.08, 0.06, 0.98);
        t.error = Color::srgba(0.99, 0.42, 0.30, 0.98);
        t.on_error = Color::srgba(0.08, 0.05, 0.04, 0.98);
        t.success = Color::srgba(0.32, 0.84, 0.58, 0.98);
        t.warning = Color::srgba(0.99, 0.58, 0.30, 0.98);
        t.outline = Color::NONE;
        t.outline_variant = Color::NONE;
        t.focus_ring = Color::srgba(0.95, 0.78, 0.42, 0.32);
        t.scrim = Color::srgba(0.06, 0.06, 0.07, 0.52);
        t.radius_sm = 6.0;
        t.radius_md = 10.0;
        t.radius_lg = 14.0;
        t.outline_width = 0.0;
        t
    }

    /// Strictly borderless smoked coastal night glass palette with restrained teal/amber/coral accents.
    #[must_use]
    pub const fn coastal_night() -> Self {
        let mut t = base_metrics();
        t.surface = Color::srgba(0.055, 0.068, 0.094, 0.86);
        t.surface_dim = Color::srgba(0.045, 0.055, 0.078, 0.62);
        t.surface_bright = Color::srgba(0.140, 0.165, 0.215, 0.84);
        t.surface_container = Color::srgba(0.100, 0.120, 0.162, 0.80);
        t.surface_container_high = Color::srgba(0.155, 0.182, 0.238, 0.86);
        t.on_surface = Color::srgba(0.95, 0.97, 0.99, 0.98);
        t.on_surface_variant = Color::srgba(0.72, 0.80, 0.88, 0.90);
        t.primary = Color::srgba(0.28, 0.86, 0.84, 0.96);
        t.on_primary = Color::srgba(0.04, 0.07, 0.09, 0.98);
        t.primary_container = Color::srgba(0.28, 0.86, 0.84, 0.28);
        t.on_primary_container = Color::srgba(0.92, 0.99, 0.99, 0.98);
        t.secondary = Color::srgba(0.98, 0.72, 0.38, 0.96);
        t.on_secondary = Color::srgba(0.08, 0.06, 0.04, 0.98);
        t.tertiary = Color::srgba(0.98, 0.44, 0.56, 0.96);
        t.on_tertiary = Color::srgba(0.08, 0.04, 0.06, 0.98);
        t.error = Color::srgba(0.98, 0.36, 0.34, 0.98);
        t.on_error = Color::WHITE;
        t.success = Color::srgba(0.30, 0.86, 0.60, 0.98);
        t.warning = Color::srgba(0.98, 0.72, 0.32, 0.98);
        t.outline = Color::NONE;
        t.outline_variant = Color::NONE;
        t.focus_ring = Color::srgba(0.28, 0.86, 0.84, 0.30);
        t.scrim = Color::srgba(0.02, 0.03, 0.06, 0.62);
        t.radius_sm = 6.0;
        t.radius_md = 10.0;
        t.radius_lg = 14.0;
        t.outline_width = 0.0;
        t
    }

    /// Returns `true` when this theme specifies strictly zero-border tonal layouts.
    #[must_use]
    pub const fn is_borderless(&self) -> bool {
        !self.outline_width.is_finite() || self.outline_width <= 0.0
    }

    /// Returns the uniform [`UiRect`] border width dictated by [`Self::outline_width`]
    /// (`UiRect::ZERO` for borderless themes).
    #[must_use]
    pub const fn border_rect(&self) -> UiRect {
        if self.is_borderless() {
            UiRect::ZERO
        } else {
            UiRect::all(Val::Px(self.outline_width))
        }
    }

    /// Smoothly interpolates all colors (in linear RGBA space) and scalar tokens between `self`
    /// and `other` for `t` clamped to `[0.0, 1.0]` (`NaN` maps safely to `0.0`).
    #[must_use]
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        let u = sanitize_unit_t(t);
        Self {
            surface: lerp_color_linear(self.surface, other.surface, u),
            surface_dim: lerp_color_linear(self.surface_dim, other.surface_dim, u),
            surface_bright: lerp_color_linear(self.surface_bright, other.surface_bright, u),
            surface_container: lerp_color_linear(
                self.surface_container,
                other.surface_container,
                u,
            ),
            surface_container_high: lerp_color_linear(
                self.surface_container_high,
                other.surface_container_high,
                u,
            ),
            on_surface: lerp_color_linear(self.on_surface, other.on_surface, u),
            on_surface_variant: lerp_color_linear(
                self.on_surface_variant,
                other.on_surface_variant,
                u,
            ),
            primary: lerp_color_linear(self.primary, other.primary, u),
            on_primary: lerp_color_linear(self.on_primary, other.on_primary, u),
            primary_container: lerp_color_linear(
                self.primary_container,
                other.primary_container,
                u,
            ),
            on_primary_container: lerp_color_linear(
                self.on_primary_container,
                other.on_primary_container,
                u,
            ),
            secondary: lerp_color_linear(self.secondary, other.secondary, u),
            on_secondary: lerp_color_linear(self.on_secondary, other.on_secondary, u),
            tertiary: lerp_color_linear(self.tertiary, other.tertiary, u),
            on_tertiary: lerp_color_linear(self.on_tertiary, other.on_tertiary, u),
            error: lerp_color_linear(self.error, other.error, u),
            on_error: lerp_color_linear(self.on_error, other.on_error, u),
            success: lerp_color_linear(self.success, other.success, u),
            warning: lerp_color_linear(self.warning, other.warning, u),
            outline: lerp_color_linear(self.outline, other.outline, u),
            outline_variant: lerp_color_linear(self.outline_variant, other.outline_variant, u),
            focus_ring: lerp_color_linear(self.focus_ring, other.focus_ring, u),
            scrim: lerp_color_linear(self.scrim, other.scrim, u),
            font_size_xs: lerp_scalar(self.font_size_xs, other.font_size_xs, u),
            font_size_sm: lerp_scalar(self.font_size_sm, other.font_size_sm, u),
            font_size_md: lerp_scalar(self.font_size_md, other.font_size_md, u),
            font_size_lg: lerp_scalar(self.font_size_lg, other.font_size_lg, u),
            font_size_xl: lerp_scalar(self.font_size_xl, other.font_size_xl, u),
            font_size_2xl: lerp_scalar(self.font_size_2xl, other.font_size_2xl, u),
            spacing_xs: lerp_scalar(self.spacing_xs, other.spacing_xs, u),
            spacing_sm: lerp_scalar(self.spacing_sm, other.spacing_sm, u),
            spacing_md: lerp_scalar(self.spacing_md, other.spacing_md, u),
            spacing_lg: lerp_scalar(self.spacing_lg, other.spacing_lg, u),
            spacing_xl: lerp_scalar(self.spacing_xl, other.spacing_xl, u),
            spacing_2xl: lerp_scalar(self.spacing_2xl, other.spacing_2xl, u),
            radius_none: lerp_scalar(self.radius_none, other.radius_none, u),
            radius_sm: lerp_scalar(self.radius_sm, other.radius_sm, u),
            radius_md: lerp_scalar(self.radius_md, other.radius_md, u),
            radius_lg: lerp_scalar(self.radius_lg, other.radius_lg, u),
            radius_full: lerp_scalar(self.radius_full, other.radius_full, u),
            duration_instant: lerp_scalar(self.duration_instant, other.duration_instant, u),
            duration_fast: lerp_scalar(self.duration_fast, other.duration_fast, u),
            duration_normal: lerp_scalar(self.duration_normal, other.duration_normal, u),
            duration_slow: lerp_scalar(self.duration_slow, other.duration_slow, u),
            shadow_sm: lerp_scalar(self.shadow_sm, other.shadow_sm, u),
            shadow_md: lerp_scalar(self.shadow_md, other.shadow_md, u),
            shadow_lg: lerp_scalar(self.shadow_lg, other.shadow_lg, u),
            outline_width: lerp_scalar(self.outline_width, other.outline_width, u).max(0.0),
        }
    }

    /// Esolve.
    #[must_use]
    pub const fn resolve(&self, token: &ThemedColor) -> Color {
        match token {
            ThemedColor::BackgroundSurface => self.surface,
            ThemedColor::BackgroundSurfaceDim => self.surface_dim,
            ThemedColor::BackgroundSurfaceBright => self.surface_bright,
            ThemedColor::BackgroundSurfaceContainer => self.surface_container,
            ThemedColor::BackgroundSurfaceContainerHigh => self.surface_container_high,
            ThemedColor::BackgroundPrimary => self.primary,
            ThemedColor::BackgroundPrimaryContainer => self.primary_container,
            ThemedColor::BackgroundSecondary => self.secondary,
            ThemedColor::BackgroundTertiary => self.tertiary,
            ThemedColor::BackgroundError => self.error,
            ThemedColor::TextOnSurface => self.on_surface,
            ThemedColor::TextOnSurfaceVariant => self.on_surface_variant,
            ThemedColor::TextOnPrimary => self.on_primary,
            ThemedColor::TextOnPrimaryContainer => self.on_primary_container,
            ThemedColor::TextOnSecondary => self.on_secondary,
            ThemedColor::TextOnTertiary => self.on_tertiary,
            ThemedColor::TextOnError => self.on_error,
            ThemedColor::BorderOutline => self.outline,
            ThemedColor::BorderOutlineVariant => self.outline_variant,
            ThemedColor::BorderFocusRing => self.focus_ring,
        }
    }

    /// Deserializes a `ThemeTokens` from a JSON string.
    ///
    /// # Errors
    ///
    /// Returns an error if the JSON is malformed or does not match the expected schema.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// Serializes this `ThemeTokens` to a JSON string.
    ///
    /// # Errors
    ///
    /// Returns an error if serialization fails.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Loads `ThemeTokens` from a JSON file on disk.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be read or contains invalid JSON.
    pub fn from_file(
        path: impl AsRef<std::path::Path>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let content = std::fs::read_to_string(path)?;
        Ok(Self::from_json(&content)?)
    }

    /// Returns a font size scaled dynamically for `HiDPI` window scale factors and display zoom.
    #[must_use]
    pub fn scaled_font_size(&self, base_px: f32, scale_factor: f32) -> f32 {
        (base_px * scale_factor).max(6.0)
    }
}
