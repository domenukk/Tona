//! Unified, CSS-inspired declarative [`Bg`] background value for VUT widgets.
//!
//! Works identically across `.bg(...)` method chaining and `vut! { Widget { bg: ... } }` for solid
//! colors, 2- or 3-stop perceptual `OKLab` linear/radial/conic gradients, directional and radial
//! translucent-to-opaque ramps, GPU-animated procedural shaders (`aurora`, `caustic`, `pulse`), and
//! frosted/liquid glass surfaces.

use core::ops::RangeInclusive;

use bevy::prelude::*;
#[cfg(feature = "glass")]
use vut_core::GlassOpacityRamp;
use vut_core::{GradientFillSpec, OklchColor, RgbaColor, ShapeContour, StylizedSurfaceSpec};

const DEFAULT_AURORA_SPEED: f32 = 0.65;
const DEFAULT_CAUSTIC_SPEED: f32 = 0.85;
const DEFAULT_PULSE_SPEED: f32 = 1.0;

/// Converts `Color`, `RgbaColor`, `Srgba`, `LinearRgba`, or `OklchColor` into [`RgbaColor`].
pub trait IntoBgColor: Copy {
    /// Converts `self` into an `sRGB` [`RgbaColor`].
    #[must_use]
    fn into_rgba_color(self) -> RgbaColor;
}

impl IntoBgColor for RgbaColor {
    #[inline]
    fn into_rgba_color(self) -> RgbaColor {
        self
    }
}

impl IntoBgColor for Color {
    #[inline]
    fn into_rgba_color(self) -> RgbaColor {
        let s = self.to_srgba();
        RgbaColor::new(s.red, s.green, s.blue, s.alpha)
    }
}

impl IntoBgColor for Srgba {
    #[inline]
    fn into_rgba_color(self) -> RgbaColor {
        RgbaColor::new(self.red, self.green, self.blue, self.alpha)
    }
}

impl IntoBgColor for LinearRgba {
    #[inline]
    fn into_rgba_color(self) -> RgbaColor {
        Color::LinearRgba(self).into_rgba_color()
    }
}

impl IntoBgColor for OklchColor {
    #[inline]
    fn into_rgba_color(self) -> RgbaColor {
        self.to_rgba()
    }
}

/// Converts a 2-stop `[start, end]` or 3-stop `[start, mid, end]` color array into three
/// perceptual `OKLab`-interpolated [`RgbaColor`] stops with zero heap allocation.
pub trait IntoBgStops {
    /// Expands `self` into `[start, mid, end]` stops.
    #[must_use]
    fn into_three_stops(self) -> [RgbaColor; 3];
}

impl<C: IntoBgColor> IntoBgStops for [C; 2] {
    #[inline]
    fn into_three_stops(self) -> [RgbaColor; 3] {
        let a = self[0].into_rgba_color();
        let b = self[1].into_rgba_color();
        [a, a.lerp_oklab(b, 0.5), b]
    }
}

impl<C: IntoBgColor> IntoBgStops for [C; 3] {
    #[inline]
    fn into_three_stops(self) -> [RgbaColor; 3] {
        [
            self[0].into_rgba_color(),
            self[1].into_rgba_color(),
            self[2].into_rgba_color(),
        ]
    }
}

/// Frosted or liquid glass background configuration attachable via [`Bg::glass`] / [`Bg::liquid`].
#[cfg(feature = "glass")]
#[derive(Debug, Clone, PartialEq)]
pub struct GlassBg {
    /// Underlying frosted or liquid [`crate::surfaces::GlassSurface`].
    pub surface: crate::surfaces::GlassSurface,
    /// Optional animated or tilt-reactive optical [`crate::surfaces::GlassVibe`].
    pub vibe: Option<crate::surfaces::GlassVibe>,
}

/// Unified CSS-inspired background descriptor accepted by [`super::HasModifier::bg`] and `vut!`.
#[derive(Debug, Clone, PartialEq)]
pub enum Bg {
    /// Flat solid or translucent `Color` (zero heap allocation on `Modifier`).
    Solid(Color),
    /// Perceptual `OKLab` gradient or GPU-animated procedural shader background.
    Gradient(GradientFillSpec),
    /// Full stylized contour + gradient/pattern/rim skin.
    Skin(StylizedSurfaceSpec),
    /// Frosted or liquid glass surface with optional opacity ramp and optical shader vibe.
    #[cfg(feature = "glass")]
    Glass(GlassBg),
}

impl Bg {
    /// Flat solid or translucent color background.
    #[inline]
    #[must_use]
    pub fn solid(color: impl Into<Color>) -> Self {
        Self::Solid(color.into())
    }

    /// CSS-like `linear-gradient(angle_deg, stops)` accepting `[c0, c1]` or `[c0, c1, c2]`.
    #[must_use]
    pub fn linear(angle_deg: f32, stops: impl IntoBgStops) -> Self {
        let [s0, s1, s2] = stops.into_three_stops();
        Self::Gradient(GradientFillSpec::linear(angle_deg, s0, s1, s2))
    }

    /// Directional opacity ramp transitioning `color` from `*alphas.start()` (e.g. `0.15` sheer)
    /// smoothly towards `*alphas.end()` (e.g. `0.96` opaque) along `angle_deg`.
    #[must_use]
    pub fn to_opaque(angle_deg: f32, color: impl IntoBgColor, alphas: RangeInclusive<f32>) -> Self {
        Self::Gradient(GradientFillSpec::to_opaque(
            angle_deg,
            color.into_rgba_color(),
            *alphas.start(),
            *alphas.end(),
        ))
    }

    /// CSS-like centered `radial-gradient` accepting `[inner, outer]` or `[inner, mid, outer]`.
    #[must_use]
    pub fn radial(stops: impl IntoBgStops) -> Self {
        let [s0, s1, s2] = stops.into_three_stops();
        Self::Gradient(GradientFillSpec::radial(s0, s1, s2))
    }

    /// Radial opacity ramp transitioning `color` from `*alphas.start()` at center to `*alphas.end()` at rim.
    #[must_use]
    pub fn radial_to_opaque(color: impl IntoBgColor, alphas: RangeInclusive<f32>) -> Self {
        Self::Gradient(GradientFillSpec::radial_to_opaque(
            color.into_rgba_color(),
            *alphas.start(),
            *alphas.end(),
        ))
    }

    /// CSS-like `conic-gradient(from angle_deg, stops)` accepting 2 or 3 stops.
    #[must_use]
    pub fn conic(angle_deg: f32, stops: impl IntoBgStops) -> Self {
        let [s0, s1, s2] = stops.into_three_stops();
        Self::Gradient(GradientFillSpec::conic(angle_deg, s0, s1, s2))
    }

    /// GPU-animated 3-stop `OKLab` aurora / silk mesh-gradient shader background.
    #[must_use]
    pub fn aurora(stops: impl IntoBgStops) -> Self {
        let [s0, s1, s2] = stops.into_three_stops();
        Self::Gradient(GradientFillSpec::aurora(s0, s1, s2, DEFAULT_AURORA_SPEED))
    }

    /// GPU-animated liquid caustic & specular wave shader background along `angle_deg`.
    #[must_use]
    pub fn caustic(angle_deg: f32, stops: impl IntoBgStops) -> Self {
        let [s0, s1, s2] = stops.into_three_stops();
        Self::Gradient(GradientFillSpec::caustic(
            angle_deg,
            s0,
            s1,
            s2,
            DEFAULT_CAUSTIC_SPEED,
        ))
    }

    /// GPU-animated concentric pulse-ring shader background radiating from center.
    #[must_use]
    pub fn pulse(stops: impl IntoBgStops) -> Self {
        let [s0, s1, s2] = stops.into_three_stops();
        Self::Gradient(GradientFillSpec::pulse(s0, s1, s2, DEFAULT_PULSE_SPEED))
    }

    /// Frosted acrylic glass background at `elevation` (`1..=5`), chainable with
    /// [`Self::glass_to_opaque`], [`Self::glass_radial_to_opaque`], and [`Self::with_vibe`].
    #[cfg(feature = "glass")]
    #[must_use]
    pub const fn glass(elevation: u8) -> Self {
        Self::Glass(GlassBg {
            surface: crate::surfaces::GlassSurface::frosted(elevation),
            vibe: None,
        })
    }

    /// Refractive liquid glass background with bevel dispersion, chainable with opacity ramps & vibes.
    #[cfg(feature = "glass")]
    #[must_use]
    pub fn liquid(blur_px: f32, refraction: f32) -> Self {
        Self::Glass(GlassBg {
            surface: crate::surfaces::GlassSurface::liquid(blur_px, refraction),
            vibe: None,
        })
    }

    /// Adjusts shader animation speed (`0.0` = static interned; `> 0.0` = live GPU flow).
    #[must_use]
    pub const fn speed(mut self, speed: f32) -> Self {
        match &mut self {
            Self::Gradient(g) => *g = g.with_speed(speed),
            Self::Skin(s) => s.gradient = s.gradient.with_speed(speed),
            #[cfg(feature = "glass")]
            Self::Glass(g) => {
                if let Some(v) = &mut g.vibe {
                    v.speed = if speed > 0.0 { speed } else { 0.0 };
                }
            }
            Self::Solid(_) => {}
        }
        self
    }

    /// Adjusts the normalized midpoint stop (`0.05..=0.95`) for gradient/shader fills.
    #[must_use]
    pub const fn mid_stop(mut self, mid: f32) -> Self {
        match &mut self {
            Self::Gradient(g) => *g = g.with_mid_stop(mid),
            Self::Skin(s) => s.gradient = s.gradient.with_mid_stop(mid),
            Self::Solid(_) => {}
            #[cfg(feature = "glass")]
            Self::Glass(_) => {}
        }
        self
    }

    /// Transitions a [`Self::glass`] or [`Self::liquid`] surface from sheer refractive blur
    /// (`*alphas.start()`) smoothly towards rich opaque tint (`*alphas.end()`) along `angle_deg`.
    #[cfg(feature = "glass")]
    #[must_use]
    pub const fn glass_to_opaque(mut self, angle_deg: f32, alphas: RangeInclusive<f32>) -> Self {
        if let Self::Glass(g) = &mut self {
            g.surface.opacity_ramp =
                GlassOpacityRamp::linear(angle_deg, *alphas.start(), *alphas.end());
        }
        self
    }

    /// Transitions a [`Self::glass`] or [`Self::liquid`] surface radially from `*alphas.start()` at
    /// center to `*alphas.end()` at the outer perimeter.
    #[cfg(feature = "glass")]
    #[must_use]
    pub const fn glass_radial_to_opaque(mut self, alphas: RangeInclusive<f32>) -> Self {
        if let Self::Glass(g) = &mut self {
            g.surface.opacity_ramp = GlassOpacityRamp::radial(*alphas.start(), *alphas.end());
        }
        self
    }

    /// Attaches an animated or tilt-reactive optical [`crate::surfaces::GlassVibe`] to a glass background.
    #[cfg(feature = "glass")]
    #[must_use]
    pub const fn with_vibe(mut self, vibe: crate::surfaces::GlassVibe) -> Self {
        if let Self::Glass(g) = &mut self {
            g.vibe = Some(vibe);
        }
        self
    }

    /// Overrides the analytical [`ShapeContour`] silhouette of a gradient, skin, or glass background.
    #[must_use]
    pub fn with_contour(self, contour: ShapeContour) -> Self {
        match self {
            Self::Gradient(grad) => {
                Self::Skin(StylizedSurfaceSpec::from_contour(contour).with_gradient(grad))
            }
            Self::Skin(mut skin) => {
                skin.contour = contour;
                Self::Skin(skin)
            }
            #[cfg(feature = "glass")]
            Self::Glass(mut g) => {
                g.surface.contour = Some(contour);
                Self::Glass(g)
            }
            Self::Solid(col) => {
                let s = col.to_srgba();
                Self::Skin(
                    StylizedSurfaceSpec::from_contour(contour)
                        .with_fill(RgbaColor::new(s.red, s.green, s.blue, s.alpha)),
                )
            }
        }
    }
}

impl From<Color> for Bg {
    #[inline]
    fn from(c: Color) -> Self {
        Self::Solid(c)
    }
}

impl From<Srgba> for Bg {
    #[inline]
    fn from(c: Srgba) -> Self {
        Self::Solid(Color::Srgba(c))
    }
}

impl From<LinearRgba> for Bg {
    #[inline]
    fn from(c: LinearRgba) -> Self {
        Self::Solid(Color::LinearRgba(c))
    }
}

impl From<RgbaColor> for Bg {
    #[inline]
    fn from(c: RgbaColor) -> Self {
        Self::Solid(Color::srgba(c.r, c.g, c.b, c.a))
    }
}

impl From<OklchColor> for Bg {
    #[inline]
    fn from(c: OklchColor) -> Self {
        let r = c.to_rgba();
        Self::Solid(Color::srgba(r.r, r.g, r.b, r.a))
    }
}

impl From<GradientFillSpec> for Bg {
    #[inline]
    fn from(g: GradientFillSpec) -> Self {
        Self::Gradient(g)
    }
}

impl From<StylizedSurfaceSpec> for Bg {
    #[inline]
    fn from(s: StylizedSurfaceSpec) -> Self {
        Self::Skin(s)
    }
}
