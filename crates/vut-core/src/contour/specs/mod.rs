//! Stylized contour surface tokens, CSS-inspired static & animated shader gradients,
//! translucent-to-opaque ramps, directional edge fades, and WCAG ink contrast helpers.

use serde::{Deserialize, Serialize};

use super::{
    ShapeContour,
    sdf::{sanitize_finite, sanitize_nonneg},
};
use crate::color::{RgbaColor, ensure_min_contrast_oklch, wcag_contrast_ratio};

/// Spatial / procedural evaluation mode for [`GradientFillSpec`].
///
/// Mirrors CSS `linear-gradient`, `radial-gradient`, and `conic-gradient` alongside GPU-animated
/// procedural shader fills (`Aurora`, `Caustic`, `Pulse`), evaluated in perceptual `OKLab` space
/// with full per-stop alpha interpolation (e.g. fading from sheer translucent to `1.0` opaque).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GradientMode {
    /// Directional 3-stop linear gradient (`linear-gradient(angle_deg, stop0, stop1, stop2)`).
    #[default]
    Linear,
    /// Elliptical/circular radial gradient (`radial-gradient(circle at center_uv, inner, mid, outer)`).
    Radial,
    /// Angular sweep gradient (`conic-gradient(from angle_deg at center_uv, stop0, stop1, stop2)`).
    Conic,
    /// Smoothly flowing 3-anchor perceptual `OKLab` aurora / mesh-gradient shader (`speed > 0.0`).
    Aurora,
    /// Liquid caustic & travelling specular wave shader across `stops` (`speed > 0.0`).
    Caustic,
    /// Concentric energy pulse shader radiating across `stops` (`speed > 0.0`).
    Pulse,
}

impl GradientMode {
    /// Numeric shader mode tag (`1.0..=6.0`) consumed by `contour.tmpl.wesl`.
    #[inline]
    #[must_use]
    pub const fn shader_mode_id(self) -> f32 {
        match self {
            Self::Linear => 1.0,
            Self::Radial => 2.0,
            Self::Conic => 3.0,
            Self::Aurora => 4.0,
            Self::Caustic => 5.0,
            Self::Pulse => 6.0,
        }
    }

    /// Returns `true` when `gradient_cfg.zw` encodes `(center_u, center_v)` rather than `(cos, sin)`.
    #[inline]
    #[must_use]
    pub const fn uses_center_uv(self) -> bool {
        matches!(self, Self::Radial | Self::Aurora | Self::Pulse)
    }

    /// Returns `true` when this mode is a procedural shader capable of continuous time animation.
    #[inline]
    #[must_use]
    pub const fn supports_animation(self) -> bool {
        matches!(
            self,
            Self::Aurora | Self::Caustic | Self::Pulse | Self::Conic
        )
    }
}

const CENTER_UNIT_SCALE: f32 = 254.0;
const CENTER_HALF_Q: u8 = 127;

#[inline]
const fn encode_unit_center(uv: [f32; 2]) -> [u8; 2] {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Clamped to [0.0, 254.0] before rounding to u8"
    )]
    let u = (sanitize_finite(uv[0]).clamp(0.0, 1.0) * CENTER_UNIT_SCALE + 0.5) as u8;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Clamped to [0.0, 254.0] before rounding to u8"
    )]
    let v = (sanitize_finite(uv[1]).clamp(0.0, 1.0) * CENTER_UNIT_SCALE + 0.5) as u8;
    [if u > 254 { 254 } else { u }, if v > 254 { 254 } else { v }]
}

#[inline]
const fn decode_unit_center(q: [u8; 2]) -> [f32; 2] {
    [
        (q[0] as f32) / CENTER_UNIT_SCALE,
        (q[1] as f32) / CENTER_UNIT_SCALE,
    ]
}

/// CSS-inspired 3-stop perceptual `OKLab` gradient and procedural shader fill token (`64 B`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GradientFillSpec {
    /// When `true`, evaluates `mode` across `stops` in perceptual `OKLab` space instead of flat fill.
    pub enabled: bool,
    /// Spatial or procedural shader mode (`Linear`, `Radial`, `Conic`, `Aurora`, `Caustic`, `Pulse`).
    pub mode: GradientMode,
    /// Compact normalized focal center (`0..=254` mapping `[0.0, 1.0]^2` with `127 == 0.5` exact),
    /// packed into the 2-byte alignment padding after `(enabled, mode)`.
    center_q: [u8; 2],
    /// Three color/alpha stops `[start, mid, end]` (supports translucent-to-opaque alpha ramps).
    pub stops: [RgbaColor; 3],
    /// Normalized position of the middle stop in `0.05..=0.95`.
    pub mid_stop: f32,
    /// Flow or starting angle in degrees (`0` = left-to-right, `90` = top-to-bottom).
    pub angle_deg: f32,
    /// Animation speed multiplier (`0.0` = static interned GPU material; `> 0.0` = live shader flow,
    /// automatically paused under `A11yPreferences::reduced_motion` and when occluded).
    pub speed: f32,
}

impl Default for GradientFillSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: GradientMode::Linear,
            center_q: [CENTER_HALF_Q, CENTER_HALF_Q],
            stops: [RgbaColor::TRANSPARENT; 3],
            mid_stop: 0.5,
            angle_deg: 90.0,
            speed: 0.0,
        }
    }
}

impl GradientFillSpec {
    /// Returns the normalized focal center `[u, v]` in `[0.0, 1.0]^2` (`[0.5, 0.5]` by default).
    #[inline]
    #[must_use]
    pub const fn center_uv(&self) -> [f32; 2] {
        decode_unit_center(self.center_q)
    }

    /// Sets the normalized focal center `[u, v]` in `[0.0, 1.0]^2`.
    #[inline]
    #[must_use]
    pub const fn with_center_uv(mut self, center_uv: [f32; 2]) -> Self {
        self.center_q = encode_unit_center(center_uv);
        self
    }

    /// CSS-like 3-stop linear gradient (`0°` = left-to-right, `90°` = top-to-bottom).
    #[must_use]
    pub const fn linear(angle_deg: f32, start: RgbaColor, mid: RgbaColor, end: RgbaColor) -> Self {
        Self {
            enabled: true,
            mode: GradientMode::Linear,
            center_q: [CENTER_HALF_Q, CENTER_HALF_Q],
            stops: [start, mid, end],
            mid_stop: 0.5,
            angle_deg,
            speed: 0.0,
        }
    }

    /// CSS-like 2-stop linear gradient interpolated cleanly through perceptual `OKLab` midpoint.
    #[must_use]
    pub fn linear_two(angle_deg: f32, start: RgbaColor, end: RgbaColor) -> Self {
        let mid = start.lerp_oklab(end, 0.5);
        Self::linear(angle_deg, start, mid, end)
    }

    /// CSS-like directional opacity ramp transitioning `color` from `start_alpha` (e.g. `0.15`
    /// sheer) smoothly towards `end_alpha` (e.g. `0.96` opaque).
    #[must_use]
    pub const fn to_opaque(
        angle_deg: f32,
        color: RgbaColor,
        start_alpha: f32,
        end_alpha: f32,
    ) -> Self {
        let a0 = sanitize_nonneg(start_alpha).min(1.0);
        let a2 = sanitize_nonneg(end_alpha).min(1.0);
        let a1 = f32::midpoint(a0, a2);
        Self::linear(
            angle_deg,
            color.with_alpha(a0),
            color.with_alpha(a1),
            color.with_alpha(a2),
        )
    }

    /// CSS-like centered radial gradient (`inner` at center `[0.5, 0.5]` -> `mid` -> `outer` at rim).
    #[must_use]
    pub const fn radial(inner: RgbaColor, mid: RgbaColor, outer: RgbaColor) -> Self {
        Self {
            enabled: true,
            mode: GradientMode::Radial,
            center_q: [CENTER_HALF_Q, CENTER_HALF_Q],
            stops: [inner, mid, outer],
            mid_stop: 0.52,
            angle_deg: 0.0,
            speed: 0.0,
        }
    }

    /// CSS-like radial gradient anchored at custom normalized `center_uv` (`[0.0, 1.0]^2`).
    #[must_use]
    pub const fn radial_at(
        center_uv: [f32; 2],
        inner: RgbaColor,
        mid: RgbaColor,
        outer: RgbaColor,
    ) -> Self {
        Self::radial(inner, mid, outer).with_center_uv(center_uv)
    }

    /// Radial opacity ramp transitioning `color` from `inner_alpha` at center to `outer_alpha` at rim.
    #[must_use]
    pub const fn radial_to_opaque(color: RgbaColor, inner_alpha: f32, outer_alpha: f32) -> Self {
        let a0 = sanitize_nonneg(inner_alpha).min(1.0);
        let a2 = sanitize_nonneg(outer_alpha).min(1.0);
        let a1 = f32::midpoint(a0, a2);
        Self::radial(
            color.with_alpha(a0),
            color.with_alpha(a1),
            color.with_alpha(a2),
        )
    }

    /// CSS-like `conic-gradient` sweeping around `[0.5, 0.5]` starting from `angle_deg`.
    #[must_use]
    pub const fn conic(angle_deg: f32, start: RgbaColor, mid: RgbaColor, end: RgbaColor) -> Self {
        Self {
            enabled: true,
            mode: GradientMode::Conic,
            center_q: [CENTER_HALF_Q, CENTER_HALF_Q],
            stops: [start, mid, end],
            mid_stop: 0.5,
            angle_deg,
            speed: 0.0,
        }
    }

    /// GPU-animated 3-stop `OKLab` aurora / silk mesh-gradient shader background.
    #[must_use]
    pub const fn aurora(c0: RgbaColor, c1: RgbaColor, c2: RgbaColor, speed: f32) -> Self {
        Self {
            enabled: true,
            mode: GradientMode::Aurora,
            center_q: [CENTER_HALF_Q, CENTER_HALF_Q],
            stops: [c0, c1, c2],
            mid_stop: 0.5,
            angle_deg: 0.0,
            speed: sanitize_nonneg(speed),
        }
    }

    /// GPU-animated liquid caustic & specular wave shader background along `angle_deg`.
    #[must_use]
    pub const fn caustic(
        angle_deg: f32,
        c0: RgbaColor,
        c1: RgbaColor,
        c2: RgbaColor,
        speed: f32,
    ) -> Self {
        Self {
            enabled: true,
            mode: GradientMode::Caustic,
            center_q: [CENTER_HALF_Q, CENTER_HALF_Q],
            stops: [c0, c1, c2],
            mid_stop: 0.5,
            angle_deg,
            speed: sanitize_nonneg(speed),
        }
    }

    /// GPU-animated radial pulse-ring shader background radiating from `[0.5, 0.5]`.
    #[must_use]
    pub const fn pulse(inner: RgbaColor, mid: RgbaColor, outer: RgbaColor, speed: f32) -> Self {
        Self {
            enabled: true,
            mode: GradientMode::Pulse,
            center_q: [CENTER_HALF_Q, CENTER_HALF_Q],
            stops: [inner, mid, outer],
            mid_stop: 0.5,
            angle_deg: 0.0,
            speed: sanitize_nonneg(speed),
        }
    }

    /// Adjusts the normalized midpoint stop position (`0.05..=0.95`).
    #[must_use]
    pub const fn with_mid_stop(mut self, mid_stop: f32) -> Self {
        self.mid_stop = sanitize_finite(mid_stop).clamp(0.05, 0.95);
        self
    }

    /// Sets the animation speed (`0.0` = static interned; `> 0.0` = animated shader).
    #[must_use]
    pub const fn with_speed(mut self, speed: f32) -> Self {
        self.speed = sanitize_nonneg(speed);
        self
    }

    /// Returns `true` when this fill actively animates over time on the GPU.
    #[inline]
    #[must_use]
    pub const fn is_animated(&self) -> bool {
        self.enabled && self.mode.supports_animation() && sanitize_nonneg(self.speed) > 1.0e-4
    }
}

/// CSS-inspired solidification / opacity ramp for frosted and liquid [`GlassSpec`](crate::tokens::GlassSpec)
/// surfaces, transitioning smoothly between sheer refractive backdrop blur and rich opaque tint.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum GlassOpacityRamp {
    /// Uniform tint opacity across the entire glass surface (default).
    #[default]
    None,
    /// Directional ramp along `angle_deg` (`0°` = left-to-right, `90°` = top-to-bottom) from
    /// `start_alpha` (`0.0..=1.0`, e.g. `0.25` sheer glass) to `end_alpha` (e.g. `0.96` opaque).
    Linear {
        /// Flow angle in degrees.
        angle_deg: f32,
        /// Tint solidification at the start edge (`0.0..=1.0`).
        start_alpha: f32,
        /// Tint solidification at the end edge (`0.0..=1.0`).
        end_alpha: f32,
    },
    /// Radial ramp from `inner_alpha` at the center `[0.5, 0.5]` to `outer_alpha` at the perimeter.
    Radial {
        /// Tint solidification at the center (`0.0..=1.0`).
        inner_alpha: f32,
        /// Tint solidification at the outer rim (`0.0..=1.0`).
        outer_alpha: f32,
    },
}

impl GlassOpacityRamp {
    /// Creates a linear glass-to-opaque ramp (`0°` = left-to-right, `90°` = top-to-bottom).
    #[must_use]
    pub const fn linear(angle_deg: f32, start_alpha: f32, end_alpha: f32) -> Self {
        Self::Linear {
            angle_deg: sanitize_finite(angle_deg),
            start_alpha: sanitize_nonneg(start_alpha).min(1.0),
            end_alpha: sanitize_nonneg(end_alpha).min(1.0),
        }
    }

    /// Creates a centered radial glass-to-opaque (or opaque-core-to-glass-rim) ramp.
    #[must_use]
    pub const fn radial(inner_alpha: f32, outer_alpha: f32) -> Self {
        Self::Radial {
            inner_alpha: sanitize_nonneg(inner_alpha).min(1.0),
            outer_alpha: sanitize_nonneg(outer_alpha).min(1.0),
        }
    }

    /// Packs `(mode_and_angle, start_alpha, end_alpha)` for `GlassUniform` with zero extra bytes.
    ///
    /// Encoding: `0.0` = `None`, `-1.0` = `Radial`, `1.0 + angle_rad_in_0_tau` = `Linear`.
    #[must_use]
    pub fn pack_shader_lanes(self) -> (f32, f32, f32) {
        match self {
            Self::None => (0.0, 0.0, 0.0),
            Self::Linear {
                angle_deg,
                start_alpha,
                end_alpha,
            } => {
                let rad = crate::hud::normalize_degrees(angle_deg).to_radians();
                (
                    1.0 + rad,
                    sanitize_nonneg(start_alpha).min(1.0),
                    sanitize_nonneg(end_alpha).min(1.0),
                )
            }
            Self::Radial {
                inner_alpha,
                outer_alpha,
            } => (
                -1.0,
                sanitize_nonneg(inner_alpha).min(1.0),
                sanitize_nonneg(outer_alpha).min(1.0),
            ),
        }
    }
}

/// Optional surface pattern overlay (scanlines and/or 45-degree halftone dots).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SurfacePatternSpec {
    /// Horizontal scanline modulation opacity (`0.0` disables scanlines).
    pub scanline_opacity: f32,
    /// Vertical pitch between scanlines in logical pixels.
    pub scanline_pitch_px: f32,
    /// Diagonal 45-degree halftone grain opacity (`0.0` disables halftone).
    pub halftone_opacity: f32,
    /// Cell pitch of the halftone dot grid in logical pixels.
    pub halftone_pitch_px: f32,
    /// Pattern tint color.
    pub tint: RgbaColor,
}

impl Default for SurfacePatternSpec {
    fn default() -> Self {
        Self {
            scanline_opacity: 0.0,
            scanline_pitch_px: 3.0,
            halftone_opacity: 0.0,
            halftone_pitch_px: 5.0,
            tint: RgbaColor::new(1.0, 1.0, 1.0, 1.0),
        }
    }
}

/// Drawn offset ink drop-shadow rendered inside the node quad without clipping.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OffsetInkShadowSpec {
    /// Shadow offset `[dx, dy]` in logical pixels.
    pub offset_px: [f32; 2],
    /// Soft blur feather width in logical pixels (`0.0` for crisp graphic ink shadow).
    pub blur_px: f32,
    /// Shadow tint (`alpha == 0.0` disables shadow).
    pub color: RgbaColor,
}

impl Default for OffsetInkShadowSpec {
    fn default() -> Self {
        Self {
            offset_px: [0.0, 0.0],
            blur_px: 0.0,
            color: RgbaColor::TRANSPARENT,
        }
    }
}

impl OffsetInkShadowSpec {
    /// Returns the unscaled `[left, right, top, bottom]` quad-inset margins in logical pixels
    /// reserved inside a node quad for this offset ink shadow and `outer_halo_px`.
    #[must_use]
    pub const fn raw_inset_lrtb(self, outer_halo_px: f32) -> [f32; 4] {
        let halo = sanitize_nonneg(outer_halo_px);
        let active_shadow = self.color.a > 0.001;
        let blur = if active_shadow {
            sanitize_nonneg(self.blur_px)
        } else {
            0.0
        };
        let [raw_ox, raw_oy] = self.offset_px;
        let ox = if active_shadow {
            sanitize_finite(raw_ox)
        } else {
            0.0
        };
        let oy = if active_shadow {
            sanitize_finite(raw_oy)
        } else {
            0.0
        };
        let left_sh = (if -ox > 0.0 { -ox } else { 0.0 }) + blur;
        let right_sh = (if ox > 0.0 { ox } else { 0.0 }) + blur;
        let top_sh = (if -oy > 0.0 { -oy } else { 0.0 }) + blur;
        let bot_sh = (if oy > 0.0 { oy } else { 0.0 }) + blur;
        [
            if left_sh > halo { left_sh } else { halo },
            if right_sh > halo { right_sh } else { halo },
            if top_sh > halo { top_sh } else { halo },
            if bot_sh > halo { bot_sh } else { halo },
        ]
    }

    /// Computes the inset center offset and reduced contour size `[left, right, top, bottom]`
    /// margins needed so the offset ink shadow and outer neon halo never clip at the quad border.
    ///
    /// Returns `(inset_lrtb, contour_center_offset, contour_size)`.
    #[must_use]
    pub fn compute_contour_inset(
        self,
        outer_halo_px: f32,
        size: [f32; 2],
    ) -> ([f32; 4], [f32; 2], [f32; 2]) {
        let [w, h] = size;
        if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
            return ([0.0; 4], [0.0, 0.0], [0.0, 0.0]);
        }
        let [raw_left, raw_right, raw_top, raw_bottom] = self.raw_inset_lrtb(outer_halo_px);

        let max_x_sum = (w - 2.0).max(0.0);
        let max_y_sum = (h - 2.0).max(0.0);
        let x_sum = raw_left + raw_right;
        let y_sum = raw_top + raw_bottom;
        let x_scale = if x_sum > max_x_sum && x_sum > 1e-5 {
            max_x_sum / x_sum
        } else {
            1.0
        };
        let y_scale = if y_sum > max_y_sum && y_sum > 1e-5 {
            max_y_sum / y_sum
        } else {
            1.0
        };

        let left = raw_left * x_scale;
        let right = raw_right * x_scale;
        let top = raw_top * y_scale;
        let bottom = raw_bottom * y_scale;

        let cw = (w - left - right).max(1.0);
        let ch = (h - top - bottom).max(1.0);
        let cx_off = 0.5 * (left - right);
        let cy_off = 0.5 * (top - bottom);
        ([left, right, top, bottom], [cx_off, cy_off], [cw, ch])
    }
}

/// Analytical contour stroke, inline double-pinstripe, and neon rim-glow parameters.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContourRimSpec {
    /// Outer silhouette stroke color.
    pub stroke_color: RgbaColor,
    /// Outer silhouette stroke width in logical pixels (`0.0` disables stroke).
    pub stroke_width_px: f32,
    /// Inline decorative pinstripe color.
    pub pinstripe_color: RgbaColor,
    /// Inline decorative pinstripe width in logical pixels (`0.0` disables pinstripe).
    pub pinstripe_width_px: f32,
    /// Distance inset inward from the outer stroke to the pinstripe center in logical pixels.
    pub pinstripe_inset_px: f32,
    /// Inner/outer neon rim glow color.
    pub neon_glow_color: RgbaColor,
    /// Inner neon rim falloff width in logical pixels (`0.0` disables inner glow).
    pub neon_glow_px: f32,
    /// Outer halo glow spread in logical pixels (`0.0` disables outer halo).
    pub outer_halo_px: f32,
}

impl Default for ContourRimSpec {
    fn default() -> Self {
        Self {
            stroke_color: RgbaColor::TRANSPARENT,
            stroke_width_px: 0.0,
            pinstripe_color: RgbaColor::TRANSPARENT,
            pinstripe_width_px: 0.0,
            pinstripe_inset_px: 3.5,
            neon_glow_color: RgbaColor::TRANSPARENT,
            neon_glow_px: 0.0,
            outer_halo_px: 0.0,
        }
    }
}

/// Directional normalized alpha feathering (`0.0..=1.0` per edge) dissolving a surface smoothly
/// into the scene in a single GPU pass without mask textures.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EdgeFadeSpec {
    /// Left-edge smoothstep fade width as a fraction of contour width (`0.0` = crisp edge).
    pub left: f32,
    /// Right-edge smoothstep fade width as a fraction of contour width (`0.0` = crisp edge).
    pub right: f32,
    /// Top-edge smoothstep fade width as a fraction of contour height (`0.0` = crisp edge).
    pub top: f32,
    /// Bottom-edge smoothstep fade width as a fraction of contour height (`0.0` = crisp edge).
    pub bottom: f32,
}

impl EdgeFadeSpec {
    /// Crisp edges with zero directional alpha feathering.
    pub const NONE: Self = Self {
        left: 0.0,
        right: 0.0,
        top: 0.0,
        bottom: 0.0,
    };

    /// Smoothly fades alpha out toward the right (`+X`) edge across `width_ratio` (`0.0..=1.0`).
    #[must_use]
    pub const fn fade_right(width_ratio: f32) -> Self {
        Self {
            left: 0.0,
            right: width_ratio,
            top: 0.0,
            bottom: 0.0,
        }
    }

    /// Smoothly fades alpha out toward the left (`-X`) edge across `width_ratio` (`0.0..=1.0`).
    #[must_use]
    pub const fn fade_left(width_ratio: f32) -> Self {
        Self {
            left: width_ratio,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
        }
    }

    /// Smoothly fades alpha out toward the top (`-Y`) edge across `height_ratio` (`0.0..=1.0`).
    #[must_use]
    pub const fn fade_top(height_ratio: f32) -> Self {
        Self {
            left: 0.0,
            right: 0.0,
            top: height_ratio,
            bottom: 0.0,
        }
    }

    /// Smoothly fades alpha out toward the bottom (`+Y`) edge across `height_ratio` (`0.0..=1.0`).
    #[must_use]
    pub const fn fade_bottom(height_ratio: f32) -> Self {
        Self {
            left: 0.0,
            right: 0.0,
            top: 0.0,
            bottom: height_ratio,
        }
    }

    /// Smoothly fades both left and right edges symmetrically across `width_ratio` (`0.0..=0.5`).
    #[must_use]
    pub const fn symmetric_x(width_ratio: f32) -> Self {
        Self {
            left: width_ratio,
            right: width_ratio,
            top: 0.0,
            bottom: 0.0,
        }
    }

    /// Returns `true` when any edge has a positive finite fade width.
    #[must_use]
    pub const fn is_active(self) -> bool {
        sanitize_nonneg(self.left) > 1e-4
            || sanitize_nonneg(self.right) > 1e-4
            || sanitize_nonneg(self.top) > 1e-4
            || sanitize_nonneg(self.bottom) > 1e-4
    }

    /// Packs sanitized normalized `[left, right, top, bottom]` fade ratios in `[0.0, 1.0]`.
    #[must_use]
    pub const fn sanitized_array(self) -> [f32; 4] {
        [
            sanitize_nonneg(self.left).min(1.0),
            sanitize_nonneg(self.right).min(1.0),
            sanitize_nonneg(self.top).min(1.0),
            sanitize_nonneg(self.bottom).min(1.0),
        ]
    }

    /// Evaluates the directional Hermite smoothstep alpha multiplier (`0.0..=1.0`) at `uv`
    /// (`[0.0, 1.0]^2` across contour bounds), matching `contour.wesl` 1:1.
    #[must_use]
    pub const fn eval_alpha(self, uv: [f32; 2]) -> f32 {
        #[inline]
        const fn hermite_edge(edge_width: f32, dist_from_edge: f32) -> f32 {
            if edge_width <= 1e-4 {
                return 1.0;
            }
            let t = (dist_from_edge / edge_width).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        }
        let u = sanitize_finite(uv[0]).clamp(0.0, 1.0);
        let v = sanitize_finite(uv[1]).clamp(0.0, 1.0);
        let [l, r, t, b] = self.sanitized_array();
        hermite_edge(l, u)
            * hermite_edge(r, 1.0 - u)
            * hermite_edge(t, v)
            * hermite_edge(b, 1.0 - v)
    }
}

/// Opt-in stylized contour surface descriptor (usable in themes, modifiers, and widgets).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StylizedSurfaceSpec {
    /// Analytical 2D `SDF` silhouette.
    pub contour: ShapeContour,
    /// Optional explicit flat fill override (`None` inherits theme surface fill).
    pub fill: Option<RgbaColor>,
    /// Optional 3-stop perceptual `OKLab` gradient or procedural shader fill.
    pub gradient: GradientFillSpec,
    /// Optional scanline and halftone surface pattern overlay.
    pub pattern: SurfacePatternSpec,
    /// Optional drawn offset ink drop-shadow.
    pub ink_shadow: OffsetInkShadowSpec,
    /// Optional analytical stroke, double-pinstripe, and neon rim glow.
    pub rim: ContourRimSpec,
    /// Optional directional alpha feathering dissolving one or more edges smoothly into the scene.
    pub edge_fade: EdgeFadeSpec,
}

impl StylizedSurfaceSpec {
    /// Creates a minimal stylized surface specification for `contour` using theme fill inheritance.
    #[must_use]
    pub fn from_contour(contour: ShapeContour) -> Self {
        Self {
            contour,
            ..Self::default()
        }
    }

    /// Sets an explicit flat fill color.
    #[must_use]
    pub const fn with_fill(mut self, fill: RgbaColor) -> Self {
        self.fill = Some(fill);
        self
    }

    /// Sets a 3-stop perceptual `OKLab` gradient or procedural shader fill.
    #[must_use]
    pub const fn with_gradient(mut self, gradient: GradientFillSpec) -> Self {
        self.gradient = gradient;
        self
    }

    /// Sets scanline / halftone surface patterning.
    #[must_use]
    pub const fn with_pattern(mut self, pattern: SurfacePatternSpec) -> Self {
        self.pattern = pattern;
        self
    }

    /// Sets a drawn offset ink drop-shadow.
    #[must_use]
    pub const fn with_ink_shadow(mut self, ink_shadow: OffsetInkShadowSpec) -> Self {
        self.ink_shadow = ink_shadow;
        self
    }

    /// Sets contour stroke, inline pinstripe, and neon rim glow.
    #[must_use]
    pub const fn with_rim(mut self, rim: ContourRimSpec) -> Self {
        self.rim = rim;
        self
    }

    /// Sets directional alpha edge feathering (`fade_right`, `fade_left`, `fade_bottom`, etc.).
    #[must_use]
    pub const fn with_edge_fade(mut self, edge_fade: EdgeFadeSpec) -> Self {
        self.edge_fade = edge_fade;
        self
    }

    /// Promotes translucent fills/gradient stops to `1.0` opaque and disables directional `edge_fade`.
    #[must_use]
    pub const fn into_opaque(mut self) -> Self {
        if let Some(mut fill) = self.fill
            && fill.a > 0.05
        {
            fill.a = 1.0;
            self.fill = Some(fill);
        }
        if self.gradient.enabled {
            let mut idx = 0_usize;
            while idx < 3 {
                if self.gradient.stops[idx].a > 0.05 {
                    self.gradient.stops[idx].a = 1.0;
                }
                idx += 1;
            }
        }
        self.edge_fade = EdgeFadeSpec::NONE;
        self
    }

    /// Computes `[left, right, top, bottom]` content clearance combining contour silhouette
    /// geometry (`safe_content_padding`) and asymmetric shadow/halo quad insets (`raw_inset_lrtb`)
    /// so child labels center on the drawn contour face rather than drifting into the drop shadow.
    #[must_use]
    pub fn content_inset_lrtb(&self, ref_height_px: f32) -> [f32; 4] {
        let [cl, cr, ct, cb] = self.contour.safe_content_padding(ref_height_px);
        let [sl, sr, st, sb] = self.ink_shadow.raw_inset_lrtb(self.rim.outer_halo_px);
        [cl + sl, cr + sr, ct + st, cb + sb]
    }

    /// Selects a WCAG-compliant foreground ink color across all active fill/gradient stops,
    /// returning `(resolved_ink, needs_micro_shadow)`.
    #[must_use]
    pub fn contrasting_ink(&self, fallback_bg: RgbaColor, min_ratio: f32) -> (RgbaColor, bool) {
        let samples = if self.gradient.enabled {
            [
                self.gradient.stops[0].over(fallback_bg),
                self.gradient.stops[1].over(fallback_bg),
                self.gradient.stops[2].over(fallback_bg),
            ]
        } else {
            let flat = self.fill.map_or(fallback_bg, |f| f.over(fallback_bg));
            [flat, flat, flat]
        };
        let dark_cand = RgbaColor::new(0.04, 0.04, 0.08, 1.0);
        let light_cand = RgbaColor::WHITE;
        let min_dark = wcag_contrast_ratio(dark_cand, samples[0])
            .min(wcag_contrast_ratio(dark_cand, samples[1]))
            .min(wcag_contrast_ratio(dark_cand, samples[2]));
        let min_light = wcag_contrast_ratio(light_cand, samples[0])
            .min(wcag_contrast_ratio(light_cand, samples[1]))
            .min(wcag_contrast_ratio(light_cand, samples[2]));
        let (pref, worst_ratio) = if min_light >= min_dark {
            (light_cand, min_light)
        } else {
            (dark_cand, min_dark)
        };
        let target = if min_ratio.is_finite() {
            min_ratio.max(3.0)
        } else {
            4.5
        };
        let ink = ensure_min_contrast_oklch(pref, samples[1], target);
        let has_pattern =
            self.pattern.scanline_opacity > 0.08 || self.pattern.halftone_opacity > 0.12;
        (ink, worst_ratio < target || has_pattern)
    }
}
