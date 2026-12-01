//! Pluggable 3-tier design-token architecture, OKLCH seed generator, glass/shadow/gradient
//! elevation tokens, typography scale, density presets, and generalized `ThemeBlender`.

#[cfg(feature = "dtcg")]
pub mod dtcg;
pub mod icons;
pub mod presets;
pub mod schema;
pub mod spec;
pub mod typography_and_components;

use alloc::vec::Vec;

pub use icons::IconGlyph;
pub use schema::{ThemeError, ThemeFormat, ThemeManifest, ThemePatch, ThemeRegistry};
use serde::{Deserialize, Serialize};
pub use spec::{ThemeBlender, ThemeSeed, ThemeSpec};
pub use typography_and_components::{
    ButtonShape, ButtonVariant, ComponentTokens, CornerEdges, DensityTokens, FontSlot,
    FontSourceSpec, InputVariant, NineSliceSpec, RadiusScale, ScrollbarVariant, SliderVariant,
    SpacingScale, SurfaceSkin, TabVariant, TextRole, TextShadowToken, ThemeExtension, ThemeValue,
    TypographyRoleSpec, TypographyScale,
};

use crate::color::{OklchColor, RgbaColor, ensure_min_contrast_oklch, wcag_contrast_ratio};

/// Light vs. dark polarity of a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ColorScheme {
    /// Dark backdrop with bright foreground ink.
    #[default]
    Dark,
    /// Light backdrop with deep foreground ink.
    Light,
}

/// Target accessibility contrast level for algorithmic seed generation and validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ContrastLevel {
    /// WCAG 2.2 AA (`>= 4.5:1` body text, `>= 3.0:1` UI components).
    #[default]
    Standard,
    /// Enhanced readability (`>= 5.5:1` body text).
    Medium,
    /// WCAG 2.2 AAA (`>= 7.0:1` body text, crisp outlines).
    High,
}

impl ContrastLevel {
    /// Minimum required WCAG 2.2 contrast ratio for primary text.
    #[must_use]
    pub const fn min_text_ratio(self) -> f32 {
        match self {
            Self::Standard => 4.5,
            Self::Medium => 5.5,
            Self::High => 7.0,
        }
    }
}

/// High-level visual surface philosophy for seed generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SurfaceStyle {
    /// Flat crisp surfaces with subtle borders.
    Flat,
    /// Borderless warm tonal surfaces separated by fill elevation & spacing (`outline_width = 0.0`).
    #[default]
    BorderlessTonal,
    /// Classic crisp 1 px hairline bordered panels.
    Outlined,
    /// Translucent frosted glass with Dual-Kawase backdrop blur & specular rim.
    FrostedGlass,
    /// Luminous liquid glass with bevel edge refraction, vibrancy, and soft dual shadows.
    LiquidGlass,
    /// Matte tactile hardware aesthetic with subtle inset wells and sharp legibility.
    Tactile,
}

/// Stroke rendering style across surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BorderMode {
    /// Strictly zero borders (`UiRect::ZERO`).
    #[default]
    None,
    /// Standard solid border stroke.
    Solid,
    /// Subtle hairline border.
    Hairline,
    /// Directional specular rim gradient (top-left catchlight fading softly).
    SpecularGradient,
}

/// Focus ring visual rendering style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FocusRingStyle {
    /// Adapts automatically: tonal glow on borderless themes, outline on bordered themes.
    #[default]
    Auto,
    /// Crisp single outline ring.
    Outline,
    /// Strictly borderless soft tonal highlight.
    TonalGlow,
    /// High-visibility double inner+outer contrast ring (legible over any 3D/photo backdrop).
    DoubleContrast,
    /// Hidden global ring (widgets handle focus state internally).
    Hidden,
}

/// Backdrop capture layer sampled by [`GlassSpec`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BackdropLayer {
    /// Blurs the 2D/3D camera scene behind the UI pass.
    #[default]
    Scene,
    /// Blurs both the 2D/3D scene AND underlying base UI before modal/overlay layers.
    Overlay,
}

/// Runtime GPU quality tier for glass backdrop blur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GlassQuality {
    /// Full 5-mip Dual-Kawase pyramid + vibrancy + micro-grain + optional bevel refraction.
    #[default]
    High,
    /// Mobile/handheld 3-mip half-res Kawase + vibrancy + specular rim.
    Balanced,
    /// WebGL2 single-pass quarter-res Kawase + vibrancy + specular rim.
    Compat,
    /// Opaque tonal fallback (automatic under `prefers-reduced-transparency` or software renderers).
    OpaqueFallback,
}

/// Optional optical surface effect layered onto live frosted/liquid glass panels (strictly opt-in;
/// `None` incurs zero shader or CPU overhead and is automatically bypassed on flat/opaque themes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GlassVibeKind {
    /// Standard clean frosted/liquid glass with zero extra reflection or procedural passes.
    #[default]
    None,
    /// Multi-angle Fresnel studio specular reflections and prismatic bevel edge gleam responding to 3D tilt.
    PrismaticReflections,
    /// Subtle optical crystal caustic interference shimmer refracting smoothly inside the glass depth.
    CausticShimmer,
    /// Iridescent 3-octave domain-warped crystalline fractal interference tinted by the active theme.
    FractalAurora,
}

impl GlassVibeKind {
    /// Shader uniform mode identifier (`0.0` = off, `1.0` = reflections, `2.0` = caustics, `3.0` = fractal).
    #[must_use]
    pub const fn shader_mode_f32(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::PrismaticReflections => 1.0,
            Self::CausticShimmer => 2.0,
            Self::FractalAurora => 3.0,
        }
    }
}

/// Parametric frosted / liquid glass backdrop specification.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GlassSpec {
    /// Gaussian-equivalent blur radius in logical px (`0.0..=64.0`).
    pub blur_px: f32,
    /// `OKLab` chroma vibrancy multiplier (`1.0` neutral, `1.2..1.6` vibrant frosted glass).
    pub vibrancy: f32,
    /// Subtle frost micro-grain amplitude (`0.0..=0.08`) eliminating 8-bit sky/dark banding.
    pub frost_noise: f32,
    /// Liquid-glass edge lens refraction strength (`0.0` classic frosted, `0.1..0.45` liquid glass).
    pub refraction: f32,
    /// Bevel width in logical px over which edge refraction curves.
    pub bevel_px: f32,
    /// Subtle chromatic dispersion on refracted edges (`0.0..=0.02`).
    pub dispersion: f32,
    /// Surface tint color composited over blurred backdrop (alpha controls frost opacity).
    pub tint: RgbaColor,
    /// Which backdrop pyramid layer to sample.
    pub backdrop: BackdropLayer,
}

impl Default for GlassSpec {
    fn default() -> Self {
        Self {
            blur_px: 20.0,
            vibrancy: 1.3,
            frost_noise: 0.02,
            refraction: 0.0,
            bevel_px: 10.0,
            dispersion: 0.0,
            tint: RgbaColor::new(0.10, 0.12, 0.16, 0.58),
            backdrop: BackdropLayer::Scene,
        }
    }
}

impl GlassSpec {
    /// Perceptually interpolates two glass recipes.
    #[must_use]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            blur_px: self.blur_px + (other.blur_px - self.blur_px) * t,
            vibrancy: self.vibrancy + (other.vibrancy - self.vibrancy) * t,
            frost_noise: self.frost_noise + (other.frost_noise - self.frost_noise) * t,
            refraction: self.refraction + (other.refraction - self.refraction) * t,
            bevel_px: self.bevel_px + (other.bevel_px - self.bevel_px) * t,
            dispersion: self.dispersion + (other.dispersion - self.dispersion) * t,
            tint: self.tint.lerp_oklab(other.tint, t),
            backdrop: if t < 0.5 {
                self.backdrop
            } else {
                other.backdrop
            },
        }
    }
}

/// Single drop-shadow or emissive outer-glow layer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ShadowToken {
    /// Horizontal offset in logical px.
    pub offset_x: f32,
    /// Vertical offset in logical px.
    pub offset_y: f32,
    /// Blur radius in logical px.
    pub blur: f32,
    /// Spread expansion in logical px (negative pulls ambient shadow inward).
    pub spread: f32,
    /// Shadow or glow color.
    pub color: RgbaColor,
}

impl ShadowToken {
    /// Zero invisible shadow.
    pub const NONE: Self = Self {
        offset_x: 0.0,
        offset_y: 0.0,
        blur: 0.0,
        spread: 0.0,
        color: RgbaColor::TRANSPARENT,
    };

    /// Interpolates two shadows cleanly.
    #[must_use]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            offset_x: self.offset_x + (other.offset_x - self.offset_x) * t,
            offset_y: self.offset_y + (other.offset_y - self.offset_y) * t,
            blur: self.blur + (other.blur - self.blur) * t,
            spread: self.spread + (other.spread - self.spread) * t,
            color: self.color.lerp_oklab(other.color, t),
        }
    }
}

/// Recessed SDF inner-shadow token for sunken inputs, slider troughs, and hardware wells.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InsetShadowToken {
    /// Inner shadow depth offset `[x, y]` in logical px.
    pub offset: [f32; 2],
    /// Softness radius in logical px.
    pub blur: f32,
    /// Inner shadow color.
    pub color: RgbaColor,
    /// Bottom-right subtle catchlight color.
    pub highlight: RgbaColor,
}

/// Directional specular border rim gradient (gives glass & floating cards tactile depth).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RimGradientToken {
    /// Gradient angle in degrees (`155.0` = top-left catchlight to bottom-right).
    pub angle_deg: f32,
    /// Start stop color (bright edge).
    pub start: RgbaColor,
    /// End stop color (subtle/transparent edge).
    pub end: RgbaColor,
    /// Rim stroke width in logical px.
    pub width_px: f32,
}

/// Complete elevation recipe combining dual shadows (contact + ambient), optional glass,
/// optional inset well, optional specular rim, and tonal lift.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ElevationSpec {
    /// Outer shadows (typically `[contact_shadow, ambient_shadow]`; empty for flat surfaces).
    pub shadows: Vec<ShadowToken>,
    /// Optional recessed inner shadow.
    pub inset: Option<InsetShadowToken>,
    /// Optional frosted/liquid glass backdrop recipe.
    pub glass: Option<GlassSpec>,
    /// Optional angled specular rim gradient.
    pub rim: Option<RimGradientToken>,
    /// Additional lightness lift applied to surface container on dark/tonal themes (`0.0..=0.2`).
    pub tonal_lift: f32,
}

/// Status accent quintuple (`solid`, `on_solid`, `soft`, `on_soft`, `border`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StatusColorPair {
    /// Vibrant filled accent background.
    pub solid: RgbaColor,
    /// High-contrast ink on `solid`.
    pub on_solid: RgbaColor,
    /// Soft translucent/tonal pill background.
    pub soft: RgbaColor,
    /// High-contrast ink on `soft`.
    pub on_soft: RgbaColor,
    /// Border stroke accent.
    pub border: RgbaColor,
}

impl StatusColorPair {
    /// Derives a WCAG-verified status quintuple from an `OKLCH` hue and surface background.
    #[must_use]
    pub fn from_hue(
        hue: f32,
        chroma: f32,
        scheme: ColorScheme,
        surface_bg: RgbaColor,
        min_ratio: f32,
    ) -> Self {
        let is_high = min_ratio >= 6.5;
        let (solid_l, soft_l, soft_a, border_l) = match scheme {
            ColorScheme::Dark => (if is_high { 0.80 } else { 0.68 }, 0.34, 0.34, 0.56),
            ColorScheme::Light => (if is_high { 0.36 } else { 0.50 }, 0.82, 0.36, 0.58),
        };
        let solid = OklchColor::new(solid_l, chroma, hue).to_rgba();
        let on_solid_pref = if wcag_contrast_ratio(RgbaColor::WHITE, solid)
            >= wcag_contrast_ratio(RgbaColor::BLACK, solid)
        {
            RgbaColor::WHITE
        } else {
            RgbaColor::BLACK
        };
        let on_solid = ensure_min_contrast_oklch(on_solid_pref, solid, min_ratio);
        let soft = OklchColor::with_alpha(soft_l, chroma * 0.75, hue, soft_a).to_rgba();
        let soft_eff = soft.over(surface_bg);
        let on_soft_raw = OklchColor::new(
            if matches!(scheme, ColorScheme::Dark) {
                0.86
            } else {
                0.30
            },
            chroma * 0.7,
            hue,
        )
        .to_rgba();
        let on_soft = ensure_min_contrast_oklch(on_soft_raw, soft_eff, min_ratio);
        let border = OklchColor::with_alpha(border_l, chroma * 0.65, hue, 0.55).to_rgba();
        Self {
            solid,
            on_solid,
            soft,
            on_soft,
            border,
        }
    }

    /// Perceptual `OKLab` interpolation.
    #[must_use]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            solid: self.solid.lerp_oklab(other.solid, t),
            on_solid: self.on_solid.lerp_oklab(other.on_solid, t),
            soft: self.soft.lerp_oklab(other.soft, t),
            on_soft: self.on_soft.lerp_oklab(other.on_soft, t),
            border: self.border.lerp_oklab(other.border, t),
        }
    }
}

/// Non-destructive state-layer opacity tokens composited over any surface.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StateLayerTokens {
    /// Hover tint alpha (`0.08` default).
    pub hover_alpha: f32,
    /// Keyboard/gamepad focus tint alpha (`0.12` default).
    pub focus_alpha: f32,
    /// Active press tint alpha (`0.16` default).
    pub press_alpha: f32,
    /// Dragging tint alpha (`0.18` default).
    pub drag_alpha: f32,
    /// Selected surface tint alpha (`0.15` default).
    pub selected_alpha: f32,
    /// Disabled subtree opacity (`0.42` default).
    pub disabled_opacity: f32,
}

impl Default for StateLayerTokens {
    fn default() -> Self {
        Self {
            hover_alpha: 0.08,
            focus_alpha: 0.12,
            press_alpha: 0.16,
            drag_alpha: 0.18,
            selected_alpha: 0.15,
            disabled_opacity: 0.42,
        }
    }
}

/// Focus indicator visual configuration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FocusRingTokens {
    /// Rendering mode (`Auto`, `Outline`, `TonalGlow`, `DoubleContrast`, `Hidden`).
    pub style: FocusRingStyle,
    /// Primary focus accent color.
    pub color: RgbaColor,
    /// Secondary inner/outer contrast halo color for `DoubleContrast` over arbitrary backdrops.
    pub contrast_color: RgbaColor,
    /// Ring thickness in `rem` (`0.125 rem` = `2 px` at `16 px` root).
    pub width_rem: f32,
    /// Gap offset outside widget bounds in `rem`.
    pub offset_rem: f32,
}

/// 11-step neutral/primary `OKLCH` tonal ramp (`0..=10`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PaletteRamp {
    /// Stops from darkest (`[0]`) to lightest (`[10]`).
    pub stops: [RgbaColor; 11],
}

impl PaletteRamp {
    /// Synthesizes a smooth 11-stop `OKLCH` tonal ramp for `(hue, peak_chroma)`.
    #[must_use]
    pub fn from_oklch(hue: f32, peak_chroma: f32) -> Self {
        let ls = [
            0.10, 0.16, 0.23, 0.31, 0.41, 0.52, 0.63, 0.74, 0.84, 0.92, 0.97,
        ];
        let mut stops = [RgbaColor::BLACK; 11];
        for (dst, &lightness) in stops.iter_mut().zip(ls.iter()) {
            // Taper chroma gently toward extreme dark/light ends to keep pastels/blacks clean.
            let taper = 1.0 - (2.0 * lightness - 1.0) * (2.0 * lightness - 1.0) * 0.65;
            *dst = OklchColor::new(lightness, (peak_chroma * taper).max(0.0), hue).to_rgba();
        }
        Self { stops }
    }
}

/// Tier 2 semantic colors covering surfaces, content ink, accents, borders, and scrims.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SemanticColors {
    /// Outermost page/app backdrop.
    pub canvas: RgbaColor,
    /// Base surface fill.
    pub surface: RgbaColor,
    /// Slightly recessed surface fill.
    pub surface_dim: RgbaColor,
    /// Brighter emphasized surface fill.
    pub surface_bright: RgbaColor,
    /// Low-elevation card/panel container.
    pub surface_container_low: RgbaColor,
    /// Standard card/panel container.
    pub surface_container: RgbaColor,
    /// Elevated container (popovers, active cards, modals).
    pub surface_container_high: RgbaColor,
    /// Translucent glass tint surface.
    pub surface_glass: RgbaColor,
    /// Sunken well fill (inputs, tracks).
    pub surface_sunken: RgbaColor,
    /// Inverse contrast surface (tooltips, toasts).
    pub surface_inverse: RgbaColor,
    /// Modal backdrop dimming scrim.
    pub scrim: RgbaColor,

    /// Primary body/heading text ink.
    pub on_surface: RgbaColor,
    /// Secondary muted text ink (labels, metadata).
    pub on_surface_muted: RgbaColor,
    /// Subtle placeholder / caption ink.
    pub on_surface_subtle: RgbaColor,
    /// Disabled text/icon ink.
    pub on_surface_disabled: RgbaColor,
    /// Text ink on `surface_inverse`.
    pub on_inverse: RgbaColor,
    /// Hyperlink / interactive text ink.
    pub link: RgbaColor,

    /// Primary brand/action accent quintuple.
    pub primary: StatusColorPair,
    /// Secondary complementary accent quintuple.
    pub secondary: StatusColorPair,
    /// Tertiary highlight quintuple.
    pub tertiary: StatusColorPair,
    /// Informational status quintuple.
    pub info: StatusColorPair,
    /// Success / healthy status quintuple.
    pub success: StatusColorPair,
    /// Warning / caution status quintuple.
    pub warning: StatusColorPair,
    /// Error / destructive status quintuple.
    pub danger: StatusColorPair,

    /// Primary hairline/stroke outline color.
    pub outline: RgbaColor,
    /// Subtle divider/container stroke color.
    pub outline_subtle: RgbaColor,
    /// Top-left specular catchlight for glass/elevated rims.
    pub rim_highlight: RgbaColor,
    /// Bottom-right subtle edge shadow.
    pub rim_shadow: RgbaColor,
}

impl SemanticColors {
    /// Perceptual `OKLab` interpolation between two semantic color palettes.
    #[must_use]
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        Self {
            canvas: self.canvas.lerp_oklab(other.canvas, t),
            surface: self.surface.lerp_oklab(other.surface, t),
            surface_dim: self.surface_dim.lerp_oklab(other.surface_dim, t),
            surface_bright: self.surface_bright.lerp_oklab(other.surface_bright, t),
            surface_container_low: self
                .surface_container_low
                .lerp_oklab(other.surface_container_low, t),
            surface_container: self
                .surface_container
                .lerp_oklab(other.surface_container, t),
            surface_container_high: self
                .surface_container_high
                .lerp_oklab(other.surface_container_high, t),
            surface_glass: self.surface_glass.lerp_oklab(other.surface_glass, t),
            surface_sunken: self.surface_sunken.lerp_oklab(other.surface_sunken, t),
            surface_inverse: self.surface_inverse.lerp_oklab(other.surface_inverse, t),
            scrim: self.scrim.lerp_oklab(other.scrim, t),
            on_surface: self.on_surface.lerp_oklab(other.on_surface, t),
            on_surface_muted: self.on_surface_muted.lerp_oklab(other.on_surface_muted, t),
            on_surface_subtle: self
                .on_surface_subtle
                .lerp_oklab(other.on_surface_subtle, t),
            on_surface_disabled: self
                .on_surface_disabled
                .lerp_oklab(other.on_surface_disabled, t),
            on_inverse: self.on_inverse.lerp_oklab(other.on_inverse, t),
            link: self.link.lerp_oklab(other.link, t),
            primary: self.primary.lerp(other.primary, t),
            secondary: self.secondary.lerp(other.secondary, t),
            tertiary: self.tertiary.lerp(other.tertiary, t),
            info: self.info.lerp(other.info, t),
            success: self.success.lerp(other.success, t),
            warning: self.warning.lerp(other.warning, t),
            danger: self.danger.lerp(other.danger, t),
            outline: self.outline.lerp_oklab(other.outline, t),
            outline_subtle: self.outline_subtle.lerp_oklab(other.outline_subtle, t),
            rim_highlight: self.rim_highlight.lerp_oklab(other.rim_highlight, t),
            rim_shadow: self.rim_shadow.lerp_oklab(other.rim_shadow, t),
        }
    }
}
