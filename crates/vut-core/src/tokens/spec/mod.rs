//! Resolved 3-tier [`ThemeSpec`], algorithmic `OKLCH` seed generator, WCAG contrast auditor,
//! and generalized N-anchor [`ThemeBlender`].

mod blender;

use alloc::{collections::BTreeMap, string::String, vec::Vec};

pub use blender::ThemeBlender;
use serde::{Deserialize, Serialize};

use crate::{
    color::{OklchColor, RgbaColor, ensure_min_contrast_oklch, wcag_contrast_ratio},
    motion::MotionTokens,
    responsive::DensityMode,
    tokens::{
        BackdropLayer, BorderMode, ButtonVariant, ColorScheme, ComponentTokens, ContrastLevel,
        ElevationSpec, FocusRingStyle, FocusRingTokens, GlassSpec, InputVariant, InsetShadowToken,
        PaletteRamp, RadiusScale, RimGradientToken, SemanticColors, ShadowToken, SliderVariant,
        SpacingScale, StateLayerTokens, StatusColorPair, SurfaceStyle, TabVariant, ThemeValue,
        TypographyScale, presets,
    },
};

/// Seed parameters for algorithmic `OKLCH` theme generation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThemeSeed {
    /// Primary accent seed color in `OKLCH`.
    pub primary: OklchColor,
    /// Neutral base tint hue/chroma in `OKLCH`.
    pub neutral_hue: f32,
    /// Neutral tint chroma (`0.0` pure achromatic .. `0.025` warm/cool tinted).
    pub neutral_chroma: f32,
    /// Light or dark scheme.
    pub scheme: ColorScheme,
    /// Minimum accessibility contrast level.
    pub contrast: ContrastLevel,
    /// Surface finish philosophy (flat, borderless tonal, frosted glass, liquid glass, tactile).
    pub style: SurfaceStyle,
}

/// Complete resolved 3-tier theme specification powering every VUT widget and surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeSpec {
    /// Unique machine ID (e.g. `"obsidian_dark"`).
    pub id: String,
    /// Human-readable display name.
    pub display_name: String,
    /// Light or dark polarity.
    pub scheme: ColorScheme,
    /// Contrast guarantee tier.
    pub contrast: ContrastLevel,
    /// Active border mode (`None` = strictly borderless).
    pub border_mode: BorderMode,
    /// Default stroke width in logical px (`0.0` = borderless).
    pub outline_width: f32,
    /// Tier 1 neutral ramp.
    pub neutral_ramp: PaletteRamp,
    /// Tier 1 primary ramp.
    pub primary_ramp: PaletteRamp,
    /// Tier 2 semantic colors.
    pub colors: SemanticColors,
    /// Tier 2 non-destructive interaction state layers.
    pub state_layers: StateLayerTokens,
    /// Tier 2 focus ring configuration.
    pub focus_ring: FocusRingTokens,
    /// Tier 2 elevation levels `0..=5` (`0` = flat, `1` = subtle card, `2` = floating bar,
    /// `3` = popover/dropdown/glass HUD, `4` = modal/sheet, `5` = top toast/tooltip).
    pub elevations: [ElevationSpec; 6],
    /// Tier 2 typography scale & font slots.
    pub typography: TypographyScale,
    /// Tier 1 spacing scale.
    pub spacing: SpacingScale,
    /// Tier 1 radius scale.
    pub radius: RadiusScale,
    /// Tier 2 motion physics & timings.
    pub motion: MotionTokens,
    /// Tier 2 density mode preference.
    pub density: DensityMode,
    /// Tier 3 built-in component overrides.
    pub components: ComponentTokens,
    /// Open extension bag for third-party widgets (`[extensions.<key>]`).
    #[serde(default)]
    pub extensions: BTreeMap<String, ThemeValue>,
}

impl Default for ThemeSpec {
    fn default() -> Self {
        presets::obsidian_dark()
    }
}

struct SeedSurfaceBases {
    canvas: RgbaColor,
    surface: RgbaColor,
    surface_dim: RgbaColor,
    surface_bright: RgbaColor,
    c_low: RgbaColor,
    c_base: RgbaColor,
    c_high: RgbaColor,
    surface_sunken: RgbaColor,
    surface_inverse: RgbaColor,
    glass_a: f32,
    on_surface_raw: RgbaColor,
    on_muted_raw: RgbaColor,
    on_subtle_raw: RgbaColor,
    on_inv_raw: RgbaColor,
    outline_raw: RgbaColor,
    outline_sub_raw: RgbaColor,
    rim_hi: RgbaColor,
    rim_lo: RgbaColor,
    scrim: RgbaColor,
}

impl ThemeSpec {
    /// Returns `true` when this theme enforces strictly borderless surfaces.
    #[must_use]
    pub const fn is_borderless(&self) -> bool {
        matches!(self.border_mode, BorderMode::None) || self.outline_width <= 0.0
    }

    /// Clamped elevation level lookup (`0..=5`).
    #[must_use]
    pub const fn elevation(&self, level: u8) -> &ElevationSpec {
        let [e0, e1, e2, e3, e4, e5] = &self.elevations;
        match level {
            0 => e0,
            1 => e1,
            2 => e2,
            3 => e3,
            4 => e4,
            _ => e5,
        }
    }

    fn build_seed_base_surfaces(
        seed: ThemeSeed,
        is_glass: bool,
        is_liquid: bool,
    ) -> SeedSurfaceBases {
        let ch = seed.neutral_chroma;
        let hue = seed.neutral_hue;
        match seed.scheme {
            ColorScheme::Dark => SeedSurfaceBases {
                canvas: OklchColor::new(0.11, ch, hue).to_rgba(),
                surface: OklchColor::new(0.14, ch, hue).to_rgba(),
                surface_dim: OklchColor::new(0.10, ch, hue).to_rgba(),
                surface_bright: OklchColor::new(0.24, ch, hue).to_rgba(),
                c_low: OklchColor::new(0.16, ch, hue).to_rgba(),
                c_base: OklchColor::new(0.19, ch, hue).to_rgba(),
                c_high: OklchColor::new(0.24, ch, hue).to_rgba(),
                surface_sunken: OklchColor::new(0.145, ch, hue).to_rgba(),
                surface_inverse: OklchColor::new(0.95, ch * 0.4, hue).to_rgba(),
                glass_a: if is_liquid {
                    0.46
                } else if is_glass {
                    0.62
                } else {
                    0.88
                },
                on_surface_raw: OklchColor::new(0.95, ch * 0.3, hue).to_rgba(),
                on_muted_raw: OklchColor::new(0.75, ch * 0.6, hue).to_rgba(),
                on_subtle_raw: OklchColor::new(0.62, ch * 0.6, hue).to_rgba(),
                on_inv_raw: OklchColor::new(0.12, ch * 0.3, hue).to_rgba(),
                outline_raw: OklchColor::with_alpha(0.46, ch, hue, 0.55).to_rgba(),
                outline_sub_raw: OklchColor::with_alpha(0.36, ch, hue, 0.35).to_rgba(),
                rim_hi: RgbaColor::new(1.0, 1.0, 1.0, if is_liquid { 0.34 } else { 0.22 }),
                rim_lo: RgbaColor::new(0.0, 0.0, 0.0, 0.22),
                scrim: RgbaColor::new(0.02, 0.03, 0.05, 0.58),
            },
            ColorScheme::Light => SeedSurfaceBases {
                canvas: OklchColor::new(0.96, ch * 0.7, hue).to_rgba(),
                surface: OklchColor::new(0.985, ch * 0.5, hue).to_rgba(),
                surface_dim: OklchColor::new(0.93, ch * 0.8, hue).to_rgba(),
                surface_bright: RgbaColor::WHITE,
                c_low: OklchColor::new(0.96, ch * 0.6, hue).to_rgba(),
                c_base: OklchColor::new(0.935, ch * 0.7, hue).to_rgba(),
                c_high: OklchColor::new(0.90, ch * 0.8, hue).to_rgba(),
                surface_sunken: OklchColor::new(0.915, ch * 0.8, hue).to_rgba(),
                surface_inverse: OklchColor::new(0.16, ch * 0.5, hue).to_rgba(),
                glass_a: if is_liquid {
                    0.52
                } else if is_glass {
                    0.68
                } else {
                    0.92
                },
                on_surface_raw: OklchColor::new(0.16, ch * 0.5, hue).to_rgba(),
                on_muted_raw: OklchColor::new(0.40, ch * 0.6, hue).to_rgba(),
                on_subtle_raw: OklchColor::new(0.50, ch * 0.5, hue).to_rgba(),
                on_inv_raw: OklchColor::new(0.97, ch * 0.3, hue).to_rgba(),
                outline_raw: OklchColor::with_alpha(0.68, ch, hue, 0.55).to_rgba(),
                outline_sub_raw: OklchColor::with_alpha(0.80, ch, hue, 0.45).to_rgba(),
                rim_hi: RgbaColor::new(1.0, 1.0, 1.0, if is_liquid { 0.72 } else { 0.55 }),
                rim_lo: RgbaColor::new(0.0, 0.0, 0.0, 0.08),
                scrim: RgbaColor::new(0.06, 0.08, 0.12, 0.36),
            },
        }
    }

    fn build_seed_colors(seed: ThemeSeed) -> SemanticColors {
        let min_ratio = seed.contrast.min_text_ratio();
        let sec_hue = (seed.primary.h + 150.0) % 360.0;
        let ter_hue = (seed.primary.h + 45.0) % 360.0;
        let is_glass = matches!(
            seed.style,
            SurfaceStyle::FrostedGlass | SurfaceStyle::LiquidGlass
        );
        let is_liquid = matches!(seed.style, SurfaceStyle::LiquidGlass);
        let b = Self::build_seed_base_surfaces(seed, is_glass, is_liquid);

        let on_surface = ensure_min_contrast_oklch(b.on_surface_raw, b.surface, min_ratio);
        let on_surface_muted =
            ensure_min_contrast_oklch(b.on_muted_raw, b.surface, min_ratio.min(4.5));
        let on_surface_subtle = ensure_min_contrast_oklch(b.on_subtle_raw, b.surface, 3.2);
        let on_surface_disabled = on_surface_muted.with_alpha(0.46);
        let on_inverse = ensure_min_contrast_oklch(b.on_inv_raw, b.surface_inverse, min_ratio);
        let primary = StatusColorPair::from_hue(
            seed.primary.h,
            seed.primary.c,
            seed.scheme,
            b.surface,
            min_ratio,
        );
        let secondary = StatusColorPair::from_hue(
            sec_hue,
            (seed.primary.c * 0.85).max(0.08),
            seed.scheme,
            b.surface,
            min_ratio,
        );
        let tertiary = StatusColorPair::from_hue(
            ter_hue,
            (seed.primary.c * 0.80).max(0.08),
            seed.scheme,
            b.surface,
            min_ratio,
        );
        SemanticColors {
            canvas: b.canvas,
            surface: b.surface,
            surface_dim: b.surface_dim,
            surface_bright: b.surface_bright,
            surface_container_low: b.c_low,
            surface_container: b.c_base,
            surface_container_high: b.c_high,
            surface_glass: b.c_base.with_alpha(b.glass_a),
            surface_sunken: b.surface_sunken,
            surface_inverse: b.surface_inverse,
            scrim: b.scrim,
            on_surface,
            on_surface_muted,
            on_surface_subtle,
            on_surface_disabled,
            on_inverse,
            link: ensure_min_contrast_oklch(primary.solid, b.surface, min_ratio),
            primary,
            secondary,
            tertiary,
            info: StatusColorPair::from_hue(235.0, 0.14, seed.scheme, b.surface, min_ratio),
            success: StatusColorPair::from_hue(148.0, 0.14, seed.scheme, b.surface, min_ratio),
            warning: StatusColorPair::from_hue(78.0, 0.15, seed.scheme, b.surface, min_ratio),
            danger: StatusColorPair::from_hue(24.0, 0.18, seed.scheme, b.surface, min_ratio),
            outline: b.outline_raw,
            outline_subtle: b.outline_sub_raw,
            rim_highlight: b.rim_hi,
            rim_shadow: b.rim_lo,
        }
    }

    fn build_seed_elevation(seed: ThemeSeed, colors: &SemanticColors, lvl: u8) -> ElevationSpec {
        if lvl == 0 {
            return ElevationSpec::default();
        }
        let is_glass = matches!(
            seed.style,
            SurfaceStyle::FrostedGlass | SurfaceStyle::LiquidGlass
        );
        let is_liquid = matches!(seed.style, SurfaceStyle::LiquidGlass);
        let shadow_alpha_scale = if matches!(seed.scheme, ColorScheme::Dark) {
            1.0
        } else {
            0.45
        };
        let k = f32::from(lvl);
        let shadows = if matches!(seed.style, SurfaceStyle::Flat) {
            Vec::new()
        } else {
            alloc::vec![
                ShadowToken {
                    offset_x: 0.0,
                    offset_y: k * 0.8,
                    blur: k * 2.2,
                    spread: 0.0,
                    color: RgbaColor::new(0.0, 0.0, 0.0, (0.14 + 0.03 * k) * shadow_alpha_scale),
                },
                ShadowToken {
                    offset_x: 0.0,
                    offset_y: k * 3.5,
                    blur: k * 8.5,
                    spread: -k * 0.9,
                    color: RgbaColor::new(0.0, 0.0, 0.0, (0.12 + 0.045 * k) * shadow_alpha_scale),
                },
            ]
        };
        let glass = if is_glass && lvl >= 2 {
            Some(GlassSpec {
                blur_px: 10.0 + k * 6.0,
                vibrancy: if is_liquid { 1.45 } else { 1.28 },
                frost_noise: 0.022,
                refraction: if is_liquid { 0.24 } else { 0.0 },
                bevel_px: if is_liquid { 12.0 } else { 8.0 },
                dispersion: if is_liquid { 0.008 } else { 0.0 },
                tint: colors.surface_glass,
                backdrop: if lvl >= 4 {
                    BackdropLayer::Overlay
                } else {
                    BackdropLayer::Scene
                },
            })
        } else {
            None
        };
        let rim = if is_glass && lvl >= 2 {
            Some(RimGradientToken {
                angle_deg: 152.0,
                start: colors.rim_highlight,
                end: colors.rim_shadow,
                width_px: 1.0,
            })
        } else {
            None
        };
        let inset = if matches!(seed.style, SurfaceStyle::Tactile) && lvl == 1 {
            Some(InsetShadowToken {
                offset: [0.0, 1.5],
                blur: 4.0,
                color: RgbaColor::new(0.0, 0.0, 0.0, 0.35 * shadow_alpha_scale),
                highlight: colors.rim_highlight.mul_alpha(0.5),
            })
        } else {
            None
        };
        ElevationSpec {
            shadows,
            inset,
            glass,
            rim,
            tonal_lift: k * 0.025,
        }
    }

    /// Generates a complete, WCAG 2.2 AA/AAA contrast-verified theme from an `OKLCH` seed.
    #[must_use]
    pub fn from_seed(
        id: impl Into<String>,
        display_name: impl Into<String>,
        seed: ThemeSeed,
    ) -> Self {
        let neutral_ramp = PaletteRamp::from_oklch(seed.neutral_hue, seed.neutral_chroma);
        let primary_ramp = PaletteRamp::from_oklch(seed.primary.h, seed.primary.c);
        let is_glass = matches!(
            seed.style,
            SurfaceStyle::FrostedGlass | SurfaceStyle::LiquidGlass
        );
        let is_liquid = matches!(seed.style, SurfaceStyle::LiquidGlass);
        let is_borderless = matches!(
            seed.style,
            SurfaceStyle::BorderlessTonal | SurfaceStyle::FrostedGlass | SurfaceStyle::LiquidGlass
        ) && !matches!(seed.contrast, ContrastLevel::High);

        let colors = Self::build_seed_colors(seed);
        let elevations = [
            Self::build_seed_elevation(seed, &colors, 0),
            Self::build_seed_elevation(seed, &colors, 1),
            Self::build_seed_elevation(seed, &colors, 2),
            Self::build_seed_elevation(seed, &colors, 3),
            Self::build_seed_elevation(seed, &colors, 4),
            Self::build_seed_elevation(seed, &colors, 5),
        ];

        let border_mode = match (seed.contrast, seed.style) {
            (ContrastLevel::High, _) => BorderMode::Solid,
            (_, SurfaceStyle::BorderlessTonal) => BorderMode::None,
            (_, SurfaceStyle::FrostedGlass | SurfaceStyle::LiquidGlass) => {
                BorderMode::SpecularGradient
            }
            (_, SurfaceStyle::Flat | SurfaceStyle::Outlined | SurfaceStyle::Tactile) => {
                BorderMode::Hairline
            }
        };
        let outline_width = if is_borderless {
            0.0
        } else if matches!(seed.contrast, ContrastLevel::High) {
            2.0
        } else {
            1.0
        };
        let focus_style = if matches!(seed.contrast, ContrastLevel::High) {
            FocusRingStyle::DoubleContrast
        } else if is_borderless {
            FocusRingStyle::TonalGlow
        } else {
            FocusRingStyle::Outline
        };

        let mut radius = RadiusScale::default();
        if is_liquid {
            radius.md = 0.75;
            radius.lg = 1.125;
            radius.xl = 1.5;
            radius.corner_smoothing = 0.6;
        } else if matches!(seed.style, SurfaceStyle::Tactile) {
            radius.sm = 0.1875;
            radius.md = 0.3125;
            radius.lg = 0.5;
        }

        let mut components = ComponentTokens::default();
        if is_glass {
            components.button_default = ButtonVariant::Glass;
            components.input = InputVariant::Glass;
            components.tabs = TabVariant::Pill;
        } else if matches!(seed.style, SurfaceStyle::Tactile) {
            components.input = InputVariant::Sunken;
            components.slider = SliderVariant::Recessed;
            components.tabs = TabVariant::Segmented;
        }

        Self {
            id: id.into(),
            display_name: display_name.into(),
            scheme: seed.scheme,
            contrast: seed.contrast,
            border_mode,
            outline_width,
            neutral_ramp,
            primary_ramp,
            colors,
            state_layers: StateLayerTokens::default(),
            focus_ring: FocusRingTokens {
                style: focus_style,
                color: colors.primary.solid,
                contrast_color: colors.on_inverse,
                width_rem: 0.125,
                offset_rem: 0.125,
            },
            elevations,
            typography: TypographyScale::default(),
            spacing: SpacingScale::default(),
            radius,
            motion: MotionTokens::default(),
            density: DensityMode::Auto,
            components,
            extensions: BTreeMap::new(),
        }
    }

    /// Perceptually smooth `OKLab` blend between `self` and `other` (`t` in `[0.0, 1.0]`).
    ///
    /// When interpolating across Light ↔ Dark polarity, foreground ink polarity snaps cleanly
    /// at the luminance midpoint and passes through `ensure_min_contrast_oklch` so text never
    /// washes out into low-contrast mid-grey during diurnal or theme transitions.
    #[must_use]
    pub fn lerp_oklab(&self, other: &Self, t: f32) -> Self {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if t <= 0.0 {
            return self.clone();
        }
        if t >= 1.0 {
            return other.clone();
        }
        self.clone().lerp_oklab_owned(other, t)
    }

    fn lerp_oklab_owned(self, other: &Self, t: f32) -> Self {
        let blended_colors = self.colors.lerp(&other.colors, t);
        let blended_outline = self.outline_width + (other.outline_width - self.outline_width) * t;
        let blended_ring = self.focus_ring.color.lerp_oklab(other.focus_ring.color, t);
        let blended_ring_contrast = self
            .focus_ring
            .contrast_color
            .lerp_oklab(other.focus_ring.contrast_color, t);
        let polarity_differs = self.scheme != other.scheme;
        let self_glasses: [Option<GlassSpec>; 6] = [
            self.elevations[0].glass,
            self.elevations[1].glass,
            self.elevations[2].glass,
            self.elevations[3].glass,
            self.elevations[4].glass,
            self.elevations[5].glass,
        ];

        let mut out = if t < 0.5 { self } else { other.clone() };
        out.colors = blended_colors;
        if polarity_differs {
            enforce_blended_polarity_contrast(&mut out);
        }
        out.outline_width = blended_outline;
        out.focus_ring.color = blended_ring;
        out.focus_ring.contrast_color = blended_ring_contrast;
        for (dst_elev, (ga_opt, gb_elev)) in out
            .elevations
            .iter_mut()
            .zip(self_glasses.iter().zip(other.elevations.iter()))
        {
            if let (Some(ga), Some(gb)) = (*ga_opt, gb_elev.glass) {
                dst_elev.glass = Some(ga.lerp(gb, t));
            }
        }
        out
    }

    /// Audits key contrast pairs against WCAG 2.2 thresholds; returns failing pair labels.
    #[must_use]
    pub fn audit_contrast(&self) -> Vec<&'static str> {
        let min_txt = self.contrast.min_text_ratio();
        let mut failures = Vec::new();
        let checks = [
            (
                "on_surface / surface",
                self.colors.on_surface,
                self.colors.surface,
                min_txt,
            ),
            (
                "on_surface / surface_container",
                self.colors.on_surface,
                self.colors.surface_container,
                min_txt,
            ),
            (
                "on_surface_muted / surface",
                self.colors.on_surface_muted,
                self.colors.surface,
                min_txt.min(4.5),
            ),
            (
                "primary.on_solid / primary.solid",
                self.colors.primary.on_solid,
                self.colors.primary.solid,
                min_txt,
            ),
            (
                "danger.on_solid / danger.solid",
                self.colors.danger.on_solid,
                self.colors.danger.solid,
                min_txt,
            ),
            (
                "on_inverse / surface_inverse",
                self.colors.on_inverse,
                self.colors.surface_inverse,
                min_txt,
            ),
        ];
        for (name, fg, bg, req) in checks {
            if wcag_contrast_ratio(fg, bg) < req - 0.05 {
                failures.push(name);
            }
        }
        failures
    }
}

pub(super) fn enforce_blended_polarity_contrast(out: &mut ThemeSpec) {
    use crate::color::{ensure_min_contrast_oklch_with_bg, linear_luminance_pub};

    // Evaluate effective visual glass luminance composited over a dark backdrop so
    // mid-transition frosted panels never pair dark ink against darkened charcoal glass.
    let dark_backdrop = RgbaColor::new(0.08, 0.10, 0.15, 1.0);
    let glass_eff = out.colors.surface_glass.over(dark_backdrop);
    let glass_lin = glass_eff.to_linear();
    let glass_lum = linear_luminance_pub(glass_lin);
    let surf_lin = out.colors.surface.with_alpha(1.0).to_linear();
    let surf_lum = linear_luminance_pub(surf_lin);
    let use_light_ink = glass_lum < 0.30 || surf_lum < 0.28;
    let (contrast_lin, contrast_lum) = if use_light_ink {
        (glass_lin, glass_lum)
    } else {
        (surf_lin, surf_lum)
    };
    let target_ink = if use_light_ink {
        RgbaColor::new(0.96, 0.97, 0.99, 1.0)
    } else {
        RgbaColor::new(0.08, 0.09, 0.12, 1.0)
    };
    let target_muted = if use_light_ink {
        RgbaColor::new(0.80, 0.83, 0.88, 1.0)
    } else {
        RgbaColor::new(0.24, 0.27, 0.32, 1.0)
    };
    let min_ratio = out.contrast.min_text_ratio();
    out.colors.on_surface =
        ensure_min_contrast_oklch_with_bg(target_ink, contrast_lin, contrast_lum, min_ratio);
    out.colors.on_surface_muted = ensure_min_contrast_oklch_with_bg(
        target_muted,
        contrast_lin,
        contrast_lum,
        min_ratio.min(4.5),
    );
    out.colors.on_surface_subtle =
        ensure_min_contrast_oklch_with_bg(target_muted, contrast_lin, contrast_lum, 3.6);

    let pri_lin = out.colors.primary.solid.with_alpha(1.0).to_linear();
    let pri_lum = linear_luminance_pub(pri_lin);
    out.colors.primary.on_solid = ensure_min_contrast_oklch_with_bg(
        if pri_lum < 0.35 {
            RgbaColor::WHITE
        } else {
            RgbaColor::new(0.06, 0.07, 0.09, 1.0)
        },
        pri_lin,
        pri_lum,
        min_ratio,
    );

    let dng_lin = out.colors.danger.solid.with_alpha(1.0).to_linear();
    let dng_lum = linear_luminance_pub(dng_lin);
    out.colors.danger.on_solid = ensure_min_contrast_oklch_with_bg(
        if dng_lum < 0.35 {
            RgbaColor::WHITE
        } else {
            RgbaColor::new(0.06, 0.07, 0.09, 1.0)
        },
        dng_lin,
        dng_lum,
        min_ratio,
    );
}
