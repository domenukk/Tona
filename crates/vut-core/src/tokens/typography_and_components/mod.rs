//! Typography scale, font-slot descriptors, spacing/radius/density metrics, component style
//! variants, and open [`ThemeExtension`] hooks.

use alloc::{collections::BTreeMap, string::String};

use serde::{Deserialize, Serialize};

use crate::{
    color::RgbaColor,
    contour::{ShapeContour, StylizedSurfaceSpec},
    responsive::DensityMode,
};

impl TypographyScale {
    /// Returns `true` when all six font-slot sources match `other`.
    #[must_use]
    pub fn fonts_equal(&self, other: &Self) -> bool {
        self.font_sans == other.font_sans
            && self.font_display == other.font_display
            && self.font_serif == other.font_serif
            && self.font_mono == other.font_mono
            && self.font_icon == other.font_icon
            && self.font_accent == other.font_accent
    }
}

/// Logical font family slot mapped onto concrete assets or CSS family stacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FontSlot {
    /// Primary UI sans-serif font.
    #[default]
    Sans,
    /// Expressive headline / HUD display font.
    Display,
    /// Editorial serif font.
    Serif,
    /// Monospace font for code, telemetry, and numeric tables.
    Mono,
    /// Vector icon font fallback (when icon glyphs are used).
    Icon,
    /// Expressive decorative accent / brush / script font slot for thematic banners and callouts.
    Accent,
}

/// Serializable, portable external font descriptor (no hardcoded OS paths!).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FontSourceSpec {
    /// Bevy's built-in embedded fallback font.
    #[default]
    Default,
    /// Load via asset server (relative asset key such as `"fonts/ui_sans.ttf"`).
    Asset(String),
    /// Resolve via Parley CSS font-family list (e.g., `"Inter, system-ui, sans-serif"`).
    Families(String),
    /// Generic OS sans-serif UI font.
    SystemUi,
    /// Generic OS monospace UI font.
    UiMonospace,
    /// Generic OS serif font.
    UiSerif,
    /// Generic OS rounded font.
    UiRounded,
}

/// Subtle drop-shadow under HUD / glass overlay text for crisp contrast over 3D scenes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextShadowToken {
    /// Offset `[x, y]` in logical px.
    pub offset: [f32; 2],
    /// Shadow color.
    pub color: RgbaColor,
}

/// Semantic text role across apps and games.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TextRole {
    /// Large hero display headline.
    DisplayLg,
    /// Medium hero/title display.
    DisplayMd,
    /// Primary view heading.
    Headline,
    /// Card / modal / section title.
    Title,
    /// Subtitle / group header.
    Subtitle,
    /// Standard body copy.
    #[default]
    Body,
    /// Compact body / secondary paragraph.
    BodySm,
    /// Control & button label.
    Label,
    /// Micro caption / badge text.
    Caption,
    /// Code / inspector monospace text.
    Code,
    /// Large tabular numeric readout (speedometer, cash, big KPI).
    NumericLg,
    /// Standard tabular numeric readout (sliders, table cells, badge counts).
    Numeric,
}

/// Typography metrics for one [`TextRole`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TypographyRoleSpec {
    /// Font slot (`Sans`, `Display`, `Mono`, etc.).
    pub slot: FontSlot,
    /// Size in root `rem` units (`1.0 rem` = `16 px` default).
    pub size_rem: f32,
    /// Variable/static font weight (`100..=900`).
    pub weight: u16,
    /// Relative line-height multiplier (`1.15..1.6`).
    pub line_height: f32,
    /// Letter tracking in `em`.
    pub letter_spacing_em: f32,
    /// Enables OpenType `tnum` tabular figures to prevent numeric readout jitter.
    pub tabular_nums: bool,
    /// Optional subtle legibility shadow for translucent / 3D HUD overlays.
    pub shadow: Option<TextShadowToken>,
}

/// Complete semantic typography scale + pluggable font-slot definitions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypographyScale {
    /// Font source for [`FontSlot::Sans`].
    pub font_sans: FontSourceSpec,
    /// Font source for [`FontSlot::Display`].
    pub font_display: FontSourceSpec,
    /// Font source for [`FontSlot::Serif`].
    pub font_serif: FontSourceSpec,
    /// Font source for [`FontSlot::Mono`].
    pub font_mono: FontSourceSpec,
    /// Font source for [`FontSlot::Icon`].
    pub font_icon: FontSourceSpec,
    /// Font source for [`FontSlot::Accent`] (decorative script / brush / stylized display accent).
    #[serde(default)]
    pub font_accent: FontSourceSpec,
    /// Per-role specifications.
    pub display_lg: TypographyRoleSpec,
    /// Medium display role.
    pub display_md: TypographyRoleSpec,
    /// Headline role.
    pub headline: TypographyRoleSpec,
    /// Title role.
    pub title: TypographyRoleSpec,
    /// Subtitle role.
    pub subtitle: TypographyRoleSpec,
    /// Body role.
    pub body: TypographyRoleSpec,
    /// Small body role.
    pub body_sm: TypographyRoleSpec,
    /// Label role.
    pub label: TypographyRoleSpec,
    /// Caption role.
    pub caption: TypographyRoleSpec,
    /// Code role.
    pub code: TypographyRoleSpec,
    /// Large numeric HUD role.
    pub numeric_lg: TypographyRoleSpec,
    /// Standard numeric readout role.
    pub numeric: TypographyRoleSpec,
}

impl TypographyRoleSpec {
    const fn simple(
        slot: FontSlot,
        size_rem: f32,
        weight: u16,
        line_height: f32,
        letter_spacing_em: f32,
        tabular_nums: bool,
    ) -> Self {
        Self {
            slot,
            size_rem,
            weight,
            line_height,
            letter_spacing_em,
            tabular_nums,
            shadow: None,
        }
    }
}

impl Default for TypographyScale {
    fn default() -> Self {
        Self {
            font_sans: FontSourceSpec::SystemUi,
            font_display: FontSourceSpec::SystemUi,
            font_serif: FontSourceSpec::UiSerif,
            font_mono: FontSourceSpec::UiMonospace,
            font_icon: FontSourceSpec::Default,
            font_accent: FontSourceSpec::Default,
            display_lg: TypographyRoleSpec::simple(
                FontSlot::Display,
                2.25,
                700,
                1.12,
                -0.02,
                false,
            ),
            display_md: TypographyRoleSpec::simple(
                FontSlot::Display,
                1.625,
                700,
                1.18,
                -0.015,
                false,
            ),
            headline: TypographyRoleSpec::simple(FontSlot::Display, 1.25, 600, 1.25, -0.01, false),
            title: TypographyRoleSpec::simple(FontSlot::Sans, 1.0, 600, 1.3, 0.0, false),
            subtitle: TypographyRoleSpec::simple(FontSlot::Sans, 0.875, 500, 1.35, 0.01, false),
            body: TypographyRoleSpec::simple(FontSlot::Sans, 0.875, 400, 1.45, 0.0, false),
            body_sm: TypographyRoleSpec::simple(FontSlot::Sans, 0.75, 400, 1.4, 0.005, false),
            label: TypographyRoleSpec::simple(FontSlot::Sans, 0.8125, 500, 1.25, 0.01, false),
            caption: TypographyRoleSpec::simple(FontSlot::Sans, 0.75, 500, 1.25, 0.01, true),
            code: TypographyRoleSpec::simple(FontSlot::Mono, 0.8125, 400, 1.45, 0.0, true),
            numeric_lg: TypographyRoleSpec::simple(FontSlot::Display, 1.75, 700, 1.05, -0.01, true),
            numeric: TypographyRoleSpec::simple(FontSlot::Mono, 0.8125, 600, 1.2, 0.0, true),
        }
    }
}

impl TypographyScale {
    /// Looks up the role spec for `role`.
    #[must_use]
    pub const fn role(&self, role: TextRole) -> TypographyRoleSpec {
        match role {
            TextRole::DisplayLg => self.display_lg,
            TextRole::DisplayMd => self.display_md,
            TextRole::Headline => self.headline,
            TextRole::Title => self.title,
            TextRole::Subtitle => self.subtitle,
            TextRole::Body => self.body,
            TextRole::BodySm => self.body_sm,
            TextRole::Label => self.label,
            TextRole::Caption => self.caption,
            TextRole::Code => self.code,
            TextRole::NumericLg => self.numeric_lg,
            TextRole::Numeric => self.numeric,
        }
    }

    /// Looks up the configured font source for `slot`.
    #[must_use]
    pub const fn font_for(&self, slot: FontSlot) -> &FontSourceSpec {
        match slot {
            FontSlot::Sans => &self.font_sans,
            FontSlot::Display => &self.font_display,
            FontSlot::Serif => &self.font_serif,
            FontSlot::Mono => &self.font_mono,
            FontSlot::Icon => &self.font_icon,
            FontSlot::Accent => &self.font_accent,
        }
    }
}

/// Modular spacing scale in `rem`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpacingScale {
    /// `0.125 rem` (`2 px` at `16 px` root).
    pub xs: f32,
    /// `0.25 rem` (`4 px`).
    pub sm: f32,
    /// `0.5 rem` (`8 px`).
    pub md: f32,
    /// `1.0 rem` (`16 px`).
    pub lg: f32,
    /// `1.5 rem` (`24 px`).
    pub xl: f32,
    /// `2.0 rem` (`32 px`).
    pub xxl: f32,
}

impl Default for SpacingScale {
    fn default() -> Self {
        Self {
            xs: 0.125,
            sm: 0.25,
            md: 0.5,
            lg: 1.0,
            xl: 1.5,
            xxl: 2.0,
        }
    }
}

/// Corner radius scale in `rem` plus continuous corner smoothing (`0.0` circular .. `0.6` squircle).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RadiusScale {
    /// Sharp `0.0`.
    pub none: f32,
    /// Subtle `0.25 rem` (`4 px`).
    pub sm: f32,
    /// Standard `0.5 rem` (`8 px`).
    pub md: f32,
    /// Generous card `0.875 rem` (`14 px`).
    pub lg: f32,
    /// Expressive sheet/modal `1.25 rem` (`20 px`).
    pub xl: f32,
    /// Full pill (`999.0 rem`).
    pub full: f32,
    /// Corner smoothing factor (`0.0` standard arc .. `0.6` superellipse squircle).
    pub corner_smoothing: f32,
}

impl Default for RadiusScale {
    fn default() -> Self {
        Self {
            none: 0.0,
            sm: 0.25,
            md: 0.5,
            lg: 0.875,
            xl: 1.25,
            full: 999.0,
            corner_smoothing: 0.0,
        }
    }
}

/// Ergonomic control height & spacing metrics resolved from [`DensityMode`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DensityTokens {
    /// Active density mode.
    pub mode: DensityMode,
    /// Minimum visual control height in logical px.
    pub control_height_px: f32,
    /// Minimum interactive hit-box dimension in logical px (`48.0` in touch mode).
    pub min_hit_target_px: f32,
    /// Minimum gap between adjacent interactive targets in logical px.
    pub min_target_gap_px: f32,
    /// Multiplier applied to spacing scale (`0.8` compact .. `1.2` touch).
    pub spacing_multiplier: f32,
}

impl DensityTokens {
    /// Resolves concrete ergonomic metrics for `mode` and live `is_touch` modality.
    #[must_use]
    pub const fn for_mode(mode: DensityMode, is_touch: bool) -> Self {
        let eff = match mode {
            DensityMode::Auto => {
                if is_touch {
                    DensityMode::Touch
                } else {
                    DensityMode::Standard
                }
            }
            other => other,
        };
        match eff {
            DensityMode::Compact => Self {
                mode: eff,
                control_height_px: 28.0,
                min_hit_target_px: 28.0,
                min_target_gap_px: 4.0,
                spacing_multiplier: 0.8,
            },
            DensityMode::Standard | DensityMode::Auto => Self {
                mode: DensityMode::Standard,
                control_height_px: 36.0,
                min_hit_target_px: 36.0,
                min_target_gap_px: 6.0,
                spacing_multiplier: 1.0,
            },
            DensityMode::Comfortable => Self {
                mode: eff,
                control_height_px: 40.0,
                min_hit_target_px: 44.0,
                min_target_gap_px: 8.0,
                spacing_multiplier: 1.1,
            },
            DensityMode::Touch => Self {
                mode: eff,
                control_height_px: 44.0,
                min_hit_target_px: 48.0,
                min_target_gap_px: 8.0,
                spacing_multiplier: 1.18,
            },
        }
    }
}

/// Visual button style variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ButtonVariant {
    /// Filled primary accent button.
    Solid,
    /// Soft borderless tonal surface button.
    #[default]
    Soft,
    /// Transparent borderless ghost button (tonal on hover/press).
    Ghost,
    /// Crisp bordered button.
    Outline,
    /// Translucent frosted/liquid glass button with overhead specular catchlight.
    Glass,
    /// Light-skeuomorphic elevated tactile button with subtle top catchlight & grounded contact shadow.
    Tactile,
    /// Destructive danger button.
    Danger,
}

/// Geometric corner silhouette of a button (`Rounded`, `Pill`, `Squircle`, or analytical `Contour`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum ButtonShape {
    /// Standard theme-scaled rounded rectangle (`RadiusRole::Md`).
    #[default]
    Rounded,
    /// Full capsule / stadium pill (`RadiusRole::Full`).
    Pill,
    /// Soft sculptural squircle (`RadiusRole::Lg`).
    Squircle,
    /// Custom analytical 2D `SDF` silhouette with exact pointer hit-masking.
    Contour(ShapeContour),
}

/// Which corners of a styled surface receive the resolved corner radius (`0 px` on flush/docked edges).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CornerEdges {
    /// Round all four corners (floating cards, buttons, modals).
    #[default]
    All,
    /// Round only the top-left and top-right corners (bottom-docked sheets & soft keyboards).
    Top,
    /// Round only the bottom-left and bottom-right corners (top-docked bars).
    Bottom,
    /// Round only the top-left and bottom-left corners (right-docked drawers).
    Left,
    /// Round only the top-right and bottom-right corners (left-docked rails/drawers).
    Right,
    /// Square `0 px` corners on all four edges (edge-to-edge docked panes & flush bars).
    None,
}

/// Visual tab strip style variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TabVariant {
    /// Borderless tonal active highlight + monochrome inactive tabs.
    #[default]
    Tonal,
    /// Gliding capsule pill indicator.
    Pill,
    /// Segmented control trough with elevated thumb.
    Segmented,
    /// Clean bottom accent bar indicator.
    Indicator,
}

/// Visual text input style variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InputVariant {
    /// Borderless soft tonal fill.
    #[default]
    Soft,
    /// Recessed trough with subtle SDF inner shadow.
    Sunken,
    /// Crisp outlined text field.
    Outlined,
    /// Translucent frosted glass input.
    Glass,
}

/// Visual slider style variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SliderVariant {
    /// Clean slim borderless track + circular thumb.
    #[default]
    Clean,
    /// Recessed channel track with optional detents.
    Recessed,
    /// Chunky tactile pill track (mobile/touch friendly).
    Capsule,
}

/// Scrollbar visual behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ScrollbarVariant {
    /// Slim translucent overlay thumb that fades when idle.
    #[default]
    OverlayAutoHide,
    /// Always-visible subtle themed scrollbar rail.
    AlwaysVisible,
    /// Hidden scrollbar (scroll still works via touch/wheel/keys).
    Hidden,
}

/// 9-slice bitmap skin descriptor for stylized/pixel/RPG themes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NineSliceSpec {
    /// Relative asset path to texture.
    pub texture_asset: String,
    /// Slice borders `[left, right, top, bottom]` in texture px.
    pub border_px: [f32; 4],
    /// Crisp nearest-neighbor mode for pixel-art themes.
    pub pixel_crisp: bool,
}

/// Optional custom surface skinning mode.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum SurfaceSkin {
    /// Analytical GPU rounded rects, shadows, gradients, and glass shaders.
    #[default]
    Procedural,
    /// Textured 9-slice bitmap border/frame.
    NineSlice(NineSliceSpec),
    /// Analytical 2D `SDF` contour with optional `OKLab` gradient, pattern, ink shadow, and rim glow.
    ///
    /// Boxed so [`SurfaceSkin`], [`ComponentTokens`], and [`ThemeSpec`](crate::ThemeSpec) stay
    /// compact (~32–40 B instead of ~248 B) across 32-bit `wasm32` and 64-bit targets while
    /// preserving identical `serde` wire representation.
    StylizedContour(alloc::boxed::Box<StylizedSurfaceSpec>),
}

impl SurfaceSkin {
    /// Wraps a [`StylizedSurfaceSpec`] in [`Self::StylizedContour`].
    #[must_use]
    pub fn stylized(spec: StylizedSurfaceSpec) -> Self {
        Self::StylizedContour(alloc::boxed::Box::new(spec))
    }

    /// Borrows the inner [`StylizedSurfaceSpec`] when this skin is [`Self::StylizedContour`].
    #[must_use]
    pub const fn as_stylized(&self) -> Option<&StylizedSurfaceSpec> {
        match self {
            Self::StylizedContour(spec) => Some(spec),
            Self::Procedural | Self::NineSlice(_) => None,
        }
    }
}

/// Tier 3 built-in component style defaults (overridable per theme manifest).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentTokens {
    /// Default button style.
    pub button_default: ButtonVariant,
    /// Default tab strip style.
    pub tabs: TabVariant,
    /// Default text input style.
    pub input: InputVariant,
    /// Default slider style.
    pub slider: SliderVariant,
    /// Default scrollbar style.
    pub scrollbar: ScrollbarVariant,
    /// Optional surface skin for panels/cards/buttons.
    pub surface_skin: SurfaceSkin,
    /// Optional default analytical contour silhouette for surfaces and buttons.
    #[serde(default)]
    pub default_contour: Option<ShapeContour>,
}

impl Default for ComponentTokens {
    fn default() -> Self {
        Self {
            button_default: ButtonVariant::Soft,
            tabs: TabVariant::Tonal,
            input: InputVariant::Soft,
            slider: SliderVariant::Clean,
            scrollbar: ScrollbarVariant::OverlayAutoHide,
            surface_skin: SurfaceSkin::Procedural,
            default_contour: None,
        }
    }
}

/// Open-ended strongly typed value stored in custom [`ThemeExtension`] blocks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ThemeValue {
    /// Color token.
    Color(RgbaColor),
    /// Scalar float token.
    Float(f32),
    /// Boolean flag token.
    Bool(bool),
    /// String token.
    Text(String),
    /// Nested map of tokens.
    Map(BTreeMap<String, Self>),
}

/// Trait implemented by downstream crates to register custom, serializable, lerp-able theme tokens.
pub trait ThemeExtension: Clone + core::fmt::Debug + Send + Sync + 'static {
    /// Unique namespace key in external theme manifests (e.g. `"my_game.radar"`).
    const KEY: &'static str;

    /// Interpolates smoothly between `self` and `other` at `t` in `[0.0, 1.0]`.
    #[must_use]
    fn lerp(&self, other: &Self, t: f32) -> Self;
}
