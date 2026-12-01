//! Brand-free built-in theme presets covering desktop apps, web tools, games, frosted/liquid
//! glass overlays, tactile hardware studios, and WCAG AAA high-contrast accessibility.

use crate::{
    color::{OklchColor, RgbaColor},
    tokens::{
        BackdropLayer, BorderMode, ButtonVariant, ColorScheme, ContrastLevel, GlassSpec,
        InputVariant, RimGradientToken, SurfaceStyle, TabVariant, TextShadowToken, ThemeSeed,
        ThemeSpec,
    },
};

#[cfg(feature = "std")]
static BUILTIN_PRESETS_CACHE: std::sync::OnceLock<alloc::vec::Vec<ThemeSpec>> =
    std::sync::OnceLock::new();

#[cfg(feature = "std")]
fn cached_builtins() -> &'static [ThemeSpec] {
    BUILTIN_PRESETS_CACHE
        .get_or_init(build_all_builtin_presets_uncached)
        .as_slice()
}

#[cfg(feature = "std")]
fn clone_builtin(idx: usize) -> ThemeSpec {
    cached_builtins()
        .get(idx)
        .cloned()
        .unwrap_or_else(build_obsidian_dark)
}

fn build_obsidian_dark() -> ThemeSpec {
    ThemeSpec::from_seed(
        "obsidian_dark",
        "Obsidian Dark",
        ThemeSeed {
            primary: OklchColor::new(0.70, 0.15, 252.0),
            neutral_hue: 255.0,
            neutral_chroma: 0.012,
            scheme: ColorScheme::Dark,
            contrast: ContrastLevel::Standard,
            style: SurfaceStyle::Outlined,
        },
    )
}

/// Sleek dark application & IDE preset (`obsidian_dark`).
#[must_use]
pub fn obsidian_dark() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(0)
    }
    #[cfg(not(feature = "std"))]
    {
        build_obsidian_dark()
    }
}

fn build_editorial_light() -> ThemeSpec {
    ThemeSpec::from_seed(
        "editorial_light",
        "Editorial Light",
        ThemeSeed {
            primary: OklchColor::new(0.52, 0.17, 258.0),
            neutral_hue: 75.0,
            neutral_chroma: 0.008,
            scheme: ColorScheme::Light,
            contrast: ContrastLevel::Standard,
            style: SurfaceStyle::BorderlessTonal,
        },
    )
}

/// Clean warm daylight editorial / productivity preset (`editorial_light`).
#[must_use]
pub fn editorial_light() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(1)
    }
    #[cfg(not(feature = "std"))]
    {
        build_editorial_light()
    }
}

fn build_warm_daylight() -> ThemeSpec {
    let mut t = ThemeSpec::from_seed(
        "warm_daylight",
        "Warm Daylight",
        ThemeSeed {
            primary: OklchColor::new(0.62, 0.17, 32.0),
            neutral_hue: 65.0,
            neutral_chroma: 0.014,
            scheme: ColorScheme::Light,
            contrast: ContrastLevel::Standard,
            style: SurfaceStyle::BorderlessTonal,
        },
    );
    t.colors.surface_glass = t.colors.surface.with_alpha(0.84);
    t.typography.numeric_lg.shadow = Some(TextShadowToken {
        offset: [0.0, 1.5],
        color: RgbaColor::new(0.0, 0.0, 0.0, 0.28),
    });
    t
}

/// Warm borderless sunlit outdoor game HUD preset (`warm_daylight`).
#[must_use]
pub fn warm_daylight() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(2)
    }
    #[cfg(not(feature = "std"))]
    {
        build_warm_daylight()
    }
}

fn build_warm_sunset() -> ThemeSpec {
    let mut t = ThemeSpec::from_seed(
        "warm_sunset",
        "Warm Sunset",
        ThemeSeed {
            primary: OklchColor::new(0.76, 0.16, 68.0),
            neutral_hue: 38.0,
            neutral_chroma: 0.018,
            scheme: ColorScheme::Dark,
            contrast: ContrastLevel::Standard,
            style: SurfaceStyle::FrostedGlass,
        },
    );
    t.border_mode = BorderMode::None;
    t.outline_width = 0.0;
    for elev in &mut t.elevations {
        elev.rim = None;
    }
    t.colors.surface = RgbaColor::new(0.11, 0.09, 0.10, 0.86);
    t.colors.surface_container = RgbaColor::new(0.16, 0.13, 0.14, 0.88);
    t.colors.surface_glass = RgbaColor::new(0.15, 0.11, 0.13, 0.62);
    t.typography.numeric_lg.shadow = Some(TextShadowToken {
        offset: [0.0, 2.0],
        color: RgbaColor::new(0.0, 0.0, 0.0, 0.55),
    });
    t
}

/// Warm golden-hour sunset borderless game HUD preset (`warm_sunset`).
#[must_use]
pub fn warm_sunset() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(3)
    }
    #[cfg(not(feature = "std"))]
    {
        build_warm_sunset()
    }
}

fn build_midnight_glass() -> ThemeSpec {
    let mut t = ThemeSpec::from_seed(
        "midnight_glass",
        "Midnight Glass",
        ThemeSeed {
            primary: OklchColor::new(0.76, 0.15, 198.0),
            neutral_hue: 248.0,
            neutral_chroma: 0.02,
            scheme: ColorScheme::Dark,
            contrast: ContrastLevel::Standard,
            style: SurfaceStyle::FrostedGlass,
        },
    );
    t.colors.surface_glass = RgbaColor::new(0.06, 0.08, 0.13, 0.58);
    t
}

/// Smoked midnight translucent glass preset for night scenes & cinema apps (`midnight_glass`).
#[must_use]
pub fn midnight_glass() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(4)
    }
    #[cfg(not(feature = "std"))]
    {
        build_midnight_glass()
    }
}

fn build_frosted_dark() -> ThemeSpec {
    ThemeSpec::from_seed(
        "frosted_dark",
        "Frosted Dark",
        ThemeSeed {
            primary: OklchColor::new(0.74, 0.14, 218.0),
            neutral_hue: 235.0,
            neutral_chroma: 0.014,
            scheme: ColorScheme::Dark,
            contrast: ContrastLevel::Standard,
            style: SurfaceStyle::FrostedGlass,
        },
    )
}

/// Frosted dark acrylic desktop/game preset (`frosted_dark`).
#[must_use]
pub fn frosted_dark() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(5)
    }
    #[cfg(not(feature = "std"))]
    {
        build_frosted_dark()
    }
}

fn build_frosted_light() -> ThemeSpec {
    ThemeSpec::from_seed(
        "frosted_light",
        "Frosted Light",
        ThemeSeed {
            primary: OklchColor::new(0.54, 0.16, 232.0),
            neutral_hue: 220.0,
            neutral_chroma: 0.010,
            scheme: ColorScheme::Light,
            contrast: ContrastLevel::Standard,
            style: SurfaceStyle::FrostedGlass,
        },
    )
}

/// Airy frosted daylight glass preset (`frosted_light`).
#[must_use]
pub fn frosted_light() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(6)
    }
    #[cfg(not(feature = "std"))]
    {
        build_frosted_light()
    }
}

fn build_liquid_glass() -> ThemeSpec {
    let mut t = ThemeSpec::from_seed(
        "liquid_glass",
        "Liquid Glass",
        ThemeSeed {
            primary: OklchColor::new(0.75, 0.15, 205.0),
            neutral_hue: 230.0,
            neutral_chroma: 0.016,
            scheme: ColorScheme::Dark,
            contrast: ContrastLevel::Standard,
            style: SurfaceStyle::LiquidGlass,
        },
    );
    for (lvl, elev) in t.elevations.iter_mut().enumerate().skip(2) {
        let lvl_f = f32::from(u8::try_from(lvl).unwrap_or(5));
        elev.glass = Some(GlassSpec {
            blur_px: 14.0 + lvl_f * 5.0,
            vibrancy: 1.50,
            frost_noise: 0.018,
            refraction: 0.28,
            bevel_px: 14.0,
            dispersion: 0.01,
            tint: RgbaColor::new(0.14, 0.17, 0.24, 0.42),
            backdrop: if lvl >= 4 {
                BackdropLayer::Overlay
            } else {
                BackdropLayer::Scene
            },
        });
        elev.rim = Some(RimGradientToken {
            angle_deg: 148.0,
            start: RgbaColor::new(1.0, 1.0, 1.0, 0.40),
            end: RgbaColor::new(0.65, 0.85, 1.0, 0.06),
            width_px: 1.0,
        });
    }
    t.components.button_default = ButtonVariant::Glass;
    t.components.tabs = TabVariant::Pill;
    t.components.input = InputVariant::Glass;
    t
}

/// Luminous bevel-refracting liquid glass preset (`liquid_glass`).
#[must_use]
pub fn liquid_glass() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(7)
    }
    #[cfg(not(feature = "std"))]
    {
        build_liquid_glass()
    }
}

fn build_tactile_studio() -> ThemeSpec {
    ThemeSpec::from_seed(
        "tactile_studio",
        "Tactile Studio",
        ThemeSeed {
            primary: OklchColor::new(0.70, 0.18, 48.0),
            neutral_hue: 240.0,
            neutral_chroma: 0.005,
            scheme: ColorScheme::Dark,
            contrast: ContrastLevel::Standard,
            style: SurfaceStyle::Tactile,
        },
    )
}

/// Matte neutral tactile studio preset with high-legibility amber accent (`tactile_studio`).
#[must_use]
pub fn tactile_studio() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(8)
    }
    #[cfg(not(feature = "std"))]
    {
        build_tactile_studio()
    }
}

fn build_high_contrast_dark() -> ThemeSpec {
    let mut t = ThemeSpec::from_seed(
        "high_contrast_dark",
        "High Contrast Dark",
        ThemeSeed {
            primary: OklchColor::new(0.88, 0.16, 95.0),
            neutral_hue: 240.0,
            neutral_chroma: 0.0,
            scheme: ColorScheme::Dark,
            contrast: ContrastLevel::High,
            style: SurfaceStyle::Outlined,
        },
    );
    t.colors.canvas = RgbaColor::BLACK;
    t.colors.surface = RgbaColor::rgb(0.03, 0.03, 0.03);
    t.colors.surface_sunken = RgbaColor::rgb(0.02, 0.02, 0.02);
    t.colors.on_surface = RgbaColor::WHITE;
    t.colors.outline = RgbaColor::rgb(0.82, 0.82, 0.82);
    t
}

/// WCAG AAA (`>= 7:1`) dark accessibility preset (`high_contrast_dark`).
#[must_use]
pub fn high_contrast_dark() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(9)
    }
    #[cfg(not(feature = "std"))]
    {
        build_high_contrast_dark()
    }
}

fn build_high_contrast_light() -> ThemeSpec {
    let mut t = ThemeSpec::from_seed(
        "high_contrast_light",
        "High Contrast Light",
        ThemeSeed {
            primary: OklchColor::new(0.36, 0.16, 255.0),
            neutral_hue: 240.0,
            neutral_chroma: 0.0,
            scheme: ColorScheme::Light,
            contrast: ContrastLevel::High,
            style: SurfaceStyle::Outlined,
        },
    );
    t.colors.canvas = RgbaColor::WHITE;
    t.colors.surface = RgbaColor::WHITE;
    t.colors.on_surface = RgbaColor::BLACK;
    t.colors.outline = RgbaColor::rgb(0.15, 0.15, 0.15);
    t
}

/// WCAG AAA (`>= 7:1`) light accessibility preset (`high_contrast_light`).
#[must_use]
pub fn high_contrast_light() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(10)
    }
    #[cfg(not(feature = "std"))]
    {
        build_high_contrast_light()
    }
}

fn build_mobile_native_light() -> ThemeSpec {
    let mut t = ThemeSpec::from_seed(
        "mobile_native_light",
        "Mobile Native Light",
        ThemeSeed {
            primary: OklchColor::new(0.54, 0.21, 256.0),
            neutral_hue: 240.0,
            neutral_chroma: 0.005,
            scheme: ColorScheme::Light,
            contrast: ContrastLevel::Standard,
            style: SurfaceStyle::Flat,
        },
    );
    t.colors.canvas = RgbaColor::rgb(0.949, 0.949, 0.969);
    t.colors.surface = RgbaColor::WHITE;
    t.colors.surface_container = RgbaColor::WHITE;
    t.colors.surface_container_low = RgbaColor::rgb(0.976, 0.976, 0.984);
    t.colors.surface_container_high = RgbaColor::rgb(0.918, 0.922, 0.945);
    t.colors.surface_sunken = RgbaColor::rgb(0.895, 0.898, 0.922);
    t.colors.surface_glass = RgbaColor::new(0.976, 0.976, 0.984, 0.96);
    t.colors.on_surface = RgbaColor::rgb(0.055, 0.059, 0.075);
    t.colors.on_surface_muted = RgbaColor::rgb(0.275, 0.286, 0.325);
    t.colors.outline_subtle = RgbaColor::new(0.235, 0.235, 0.263, 0.18);
    t.colors.outline = RgbaColor::new(0.235, 0.235, 0.263, 0.28);
    t.border_mode = BorderMode::Hairline;
    t.outline_width = 1.0;
    for elev in &mut t.elevations {
        elev.glass = None;
        elev.shadows.clear();
        elev.rim = None;
    }
    t
}

/// Clean flat light mobile-OS native preset (`mobile_native_light`, zero glass blur/shadows).
#[must_use]
pub fn mobile_native_light() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(11)
    }
    #[cfg(not(feature = "std"))]
    {
        build_mobile_native_light()
    }
}

fn build_mobile_native_dark() -> ThemeSpec {
    let mut t = ThemeSpec::from_seed(
        "mobile_native_dark",
        "Mobile Native Dark",
        ThemeSeed {
            primary: OklchColor::new(0.68, 0.19, 254.0),
            neutral_hue: 240.0,
            neutral_chroma: 0.005,
            scheme: ColorScheme::Dark,
            contrast: ContrastLevel::Standard,
            style: SurfaceStyle::Flat,
        },
    );
    t.colors.canvas = RgbaColor::BLACK;
    t.colors.surface = RgbaColor::rgb(0.110, 0.110, 0.118);
    t.colors.surface_container = RgbaColor::rgb(0.110, 0.110, 0.118);
    t.colors.surface_container_low = RgbaColor::rgb(0.075, 0.075, 0.082);
    t.colors.surface_container_high = RgbaColor::rgb(0.173, 0.173, 0.180);
    t.colors.surface_sunken = RgbaColor::rgb(0.055, 0.055, 0.062);
    t.colors.surface_glass = RgbaColor::new(0.110, 0.110, 0.118, 0.96);
    t.colors.outline_subtle = RgbaColor::new(0.329, 0.329, 0.345, 0.55);
    t.colors.outline = RgbaColor::new(0.45, 0.45, 0.48, 0.72);
    t.border_mode = BorderMode::Hairline;
    t.outline_width = 1.0;
    for elev in &mut t.elevations {
        elev.glass = None;
        elev.shadows.clear();
        elev.rim = None;
    }
    t
}

/// Clean flat OLED dark mobile-OS native preset (`mobile_native_dark`, zero glass blur/shadows).
#[must_use]
pub fn mobile_native_dark() -> ThemeSpec {
    #[cfg(feature = "std")]
    {
        clone_builtin(12)
    }
    #[cfg(not(feature = "std"))]
    {
        build_mobile_native_dark()
    }
}

fn build_all_builtin_presets_uncached() -> alloc::vec::Vec<ThemeSpec> {
    alloc::vec![
        build_obsidian_dark(),
        build_editorial_light(),
        build_warm_daylight(),
        build_warm_sunset(),
        build_midnight_glass(),
        build_frosted_dark(),
        build_frosted_light(),
        build_liquid_glass(),
        build_tactile_studio(),
        build_high_contrast_dark(),
        build_high_contrast_light(),
        build_mobile_native_light(),
        build_mobile_native_dark(),
    ]
}

#[cfg(feature = "std")]
pub(crate) fn warm_builtins_cache() {
    BUILTIN_PRESETS_CACHE.get_or_init(build_all_builtin_presets_uncached);
}

#[cfg(feature = "std")]
pub(crate) fn cached_builtins_slice() -> &'static [ThemeSpec] {
    cached_builtins()
}

#[cfg(feature = "std")]
pub(crate) fn get_builtin_ref(id: &str) -> Option<&'static ThemeSpec> {
    let idx = match id {
        "obsidian_dark" => 0,
        "editorial_light" => 1,
        "warm_daylight" => 2,
        "warm_sunset" => 3,
        "midnight_glass" => 4,
        "frosted_dark" => 5,
        "frosted_light" => 6,
        "liquid_glass" => 7,
        "tactile_studio" => 8,
        "high_contrast_dark" => 9,
        "high_contrast_light" => 10,
        "mobile_native_light" => 11,
        "mobile_native_dark" => 12,
        _ => return None,
    };
    cached_builtins().get(idx)
}

/// Returns the 11 core built-in brand-free presets (plus `mobile_native_light`/`mobile_native_dark`
/// via [`mobile_native_light`], [`mobile_native_dark`], and [`crate::ThemeRegistry::with_builtins`]).
#[must_use]
pub fn all_builtin_presets() -> alloc::vec::Vec<ThemeSpec> {
    #[cfg(feature = "std")]
    {
        cached_builtins().iter().take(11).cloned().collect()
    }
    #[cfg(not(feature = "std"))]
    {
        let mut all = build_all_builtin_presets_uncached();
        all.truncate(11);
        all
    }
}

/// Returns all 13 built-in presets including flat native-mobile-OS themes.
#[must_use]
pub fn all_extended_builtin_presets() -> alloc::vec::Vec<ThemeSpec> {
    #[cfg(feature = "std")]
    {
        cached_builtins().to_vec()
    }
    #[cfg(not(feature = "std"))]
    {
        build_all_builtin_presets_uncached()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_preset_passes_wcag_contrast_audit() {
        for preset in all_extended_builtin_presets() {
            let failures = preset.audit_contrast();
            assert!(
                failures.is_empty(),
                "preset '{}' failed WCAG contrast audit: {failures:?}",
                preset.id
            );
        }
    }
}
