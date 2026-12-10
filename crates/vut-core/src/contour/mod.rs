//! Pure `#![no_std]` analytical 2D `SDF` surface contours and stylized surface tokens.
//!
//! Every [`ShapeContour`] variant provides an exact closed-form 2D signed distance field in
//! logical pixel coordinates (`+X` right, `+Y` down, centered at `[0.0, 0.0]`, negative inside,
//! positive outside) mirrored 1:1 by `contour_sdf.wesl` so pointer/touch hit-masking and
//! rendered GPU silhouettes match pixel-for-pixel.

mod sdf;
mod specs;

use sdf::{
    fast_hypotf, sanitize_finite, sanitize_nonneg, sd_annular_sector, sd_asymmetric_cut_card,
    sd_chamfered_octagon, sd_chevron_banner, sd_hand_drawn_ribbon, sd_regular_star, sd_rounded_arc,
    sd_rounded_box, sd_slanted_parallelogram, sd_squircle, sd_stepped_ziggurat, sd_sunburst_arch,
    sd_ticket_notch,
};
use serde::{Deserialize, Serialize};
pub use specs::{
    ContourRimSpec, EdgeFadeSpec, GlassOpacityRamp, GradientFillSpec, GradientMode,
    OffsetInkShadowSpec, StylizedSurfaceSpec, SurfacePatternSpec,
};

/// Analytical 2D `SDF` silhouette contour for non-square buttons, badges, overlays, and gauges.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum ShapeContour {
    /// Sharp axis-aligned rectangle.
    #[default]
    Rect,
    /// Rounded rectangle with uniform corner radius in logical pixels.
    RoundedRect {
        /// Corner radius in logical pixels.
        radius_px: f32,
    },
    /// Full capsule / stadium pill.
    Pill,
    /// Inscribed circle centered in the node bounds.
    Circle,
    /// Italicized parallelogram with horizontal top/bottom shear and rounded corners.
    SlantedParallelogram {
        /// Tangent of the slant angle (`> 0.0` leans top-right, `< 0.0` leans top-left; clamped to `[-1.5, 1.5]`).
        skew_tan: f32,
        /// Corner rounding radius in logical pixels.
        radius_px: f32,
    },
    /// Symmetric stepped architectural ziggurat crown flush along the bottom edge.
    SteppedDecoZiggurat {
        /// Number of stepped tiers above the base (`1..=4`).
        steps: u8,
        /// Horizontal inset per step tier in logical pixels.
        step_inset_px: f32,
    },
    /// Octagonal frame with 45-degree chamfered corners.
    ChamferedOctagon {
        /// Chamfer leg length along each axis in logical pixels.
        chamfer_px: f32,
    },
    /// Arched crown panel with a circular-segment top and optional bottom corner rounding.
    SunburstArch {
        /// Fraction of full height occupied by the arched crown (`0.05..=0.75`).
        arch_height_ratio: f32,
        /// Bottom corner rounding radius in logical pixels.
        radius_px: f32,
    },
    /// Rounded ticket / coupon silhouette with semicircular side notches.
    TicketNotch {
        /// Radius of each semicircular side cutout in logical pixels.
        notch_radius_px: f32,
        /// Outer corner radius in logical pixels.
        radius_px: f32,
    },
    /// Circular ring arc or pie-wedge sector (`+X` = `0 rad`, clockwise on screen).
    AnnularSector {
        /// Inner cutout radius as a fraction of the inscribed outer radius (`0.0..=0.96`).
        inner_r_ratio: f32,
        /// Starting angle in radians (`-FRAC_PI_2` is 12 o'clock).
        start_rad: f32,
        /// Angular sweep in radians (`0.0..=TAU`).
        sweep_rad: f32,
        /// Total linear gap clearance between adjacent sectors in logical pixels.
        gap_px: f32,
    },
    /// Organic tapered brush-stroke ribbon banner with dual-harmonic wave flow.
    HandDrawnRibbon {
        /// End taper & slant intensity (`0.0..=0.85`).
        taper: f32,
        /// Vertical wave amplitude in logical pixels.
        wave_amp_px: f32,
    },
    /// Regular `N`-point star with point `0` oriented straight upward (`-Y`).
    RegularStar {
        /// Number of outer star points (`3..=16`).
        points: u8,
        /// Inner valley radius ratio relative to outer radius (`0.18..=0.85`).
        inner_ratio: f32,
        /// Optional tip rounding radius in logical pixels.
        radius_px: f32,
    },
    /// Continuous-curvature superellipse squircle (`power = 4.0` standard, clamped to `2.0..=8.0`).
    Squircle {
        /// Corner blend radius in logical pixels.
        radius_px: f32,
        /// Superellipse exponent (`2.0` = circular corners, `4.0` = classic squircle).
        power: f32,
    },
    /// Asymmetric 4-corner 45-degree chamfered card (`0.0` keeps a sharp 90-degree corner).
    AsymmetricCutCard {
        /// Top-left corner chamfer leg in logical pixels.
        cut_tl_px: f32,
        /// Top-right corner chamfer leg in logical pixels.
        cut_tr_px: f32,
        /// Bottom-right corner chamfer leg in logical pixels.
        cut_br_px: f32,
        /// Bottom-left corner chamfer leg in logical pixels.
        cut_bl_px: f32,
    },
    /// Pointed directional chevron / pennant banner with optional tail V-notch and tip rounding.
    ChevronBanner {
        /// Signed nose tip depth in logical pixels (`> 0.0` points `+X`, `< 0.0` points `-X`).
        point_px: f32,
        /// Optional inward V-notch depth at the tail edge in logical pixels (`0.0` for a flat tail).
        tail_notch_px: f32,
        /// Optional corner/tip rounding radius in logical pixels.
        radius_px: f32,
    },
    /// Circular ring arc with exact semicircular pill end-caps contained strictly within
    /// `[start_rad, start_rad + sweep_rad]` (`+X` = `0 rad`, clockwise on screen).
    RoundedArc {
        /// Inner cutout radius as a fraction of the inscribed outer radius (`0.0..=0.96`).
        inner_r_ratio: f32,
        /// Starting angle in radians (`-FRAC_PI_2` is 12 o'clock).
        start_rad: f32,
        /// Angular sweep in radians (`0.0..=TAU`).
        sweep_rad: f32,
    },
}

const fn sanitize_positive_px(value_px: f32) -> f32 {
    if value_px.is_finite() && value_px > 0.0 {
        value_px
    } else {
        0.0
    }
}

const fn clamp_focus_radius_px(raw_px: f32, half_extent: f32) -> f32 {
    let r = sanitize_positive_px(raw_px);
    if half_extent == 0.0 || r < half_extent {
        r
    } else {
        half_extent
    }
}

impl ShapeContour {
    /// Returns the corner radius (`px`) for an axis-aligned rounded-box focus ring wrapping this
    /// contour, clamped to `min_extent_px * 0.5` when `min_extent_px > 0.0`, or `None` when the
    /// silhouette is non-rectangular (e.g., `SlantedParallelogram`, `ChevronBanner`,
    /// `SteppedDecoZiggurat`) and an axis-aligned box overlay would overhang transparent corners.
    ///
    /// When `None` is returned, `vut::focus::sync_focus_ring` hides the rectangular
    /// `FocusRingVisual` overlay so non-box contoured widgets own their focus styling directly.
    #[must_use]
    pub const fn focus_ring_radius_px(self, min_extent_px: f32) -> Option<f32> {
        let half_extent = sanitize_positive_px(min_extent_px) * 0.5;
        match self {
            Self::Rect => Some(0.0),
            Self::RoundedRect { radius_px }
            | Self::Squircle { radius_px, .. }
            | Self::TicketNotch { radius_px, .. } => {
                Some(clamp_focus_radius_px(radius_px, half_extent))
            }
            Self::Pill | Self::Circle => Some(half_extent),
            Self::ChamferedOctagon { chamfer_px } => {
                let half_chamfer = sanitize_positive_px(chamfer_px) * 0.5;
                Some(clamp_focus_radius_px(half_chamfer, half_extent))
            }
            Self::AsymmetricCutCard {
                cut_tl_px,
                cut_tr_px,
                cut_br_px,
                cut_bl_px,
            } => {
                let q_tl = sanitize_positive_px(cut_tl_px) * 0.125;
                let q_tr = sanitize_positive_px(cut_tr_px) * 0.125;
                let q_br = sanitize_positive_px(cut_br_px) * 0.125;
                let q_bl = sanitize_positive_px(cut_bl_px) * 0.125;
                let mean_half_cut = q_tl + q_tr + q_br + q_bl;
                Some(clamp_focus_radius_px(mean_half_cut, half_extent))
            }
            Self::SlantedParallelogram { .. }
            | Self::SteppedDecoZiggurat { .. }
            | Self::SunburstArch { .. }
            | Self::AnnularSector { .. }
            | Self::HandDrawnRibbon { .. }
            | Self::RegularStar { .. }
            | Self::ChevronBanner { .. }
            | Self::RoundedArc { .. } => None,
        }
    }
}

/// Compact GPU-packed representation of a [`ShapeContour`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PackedContourParams {
    /// Numeric contour variant tag matching `contour_sdf.wesl`.
    pub kind_id: u32,
    /// Four contour-specific scalar parameters `[p0, p1, p2, p3]`.
    pub params: [f32; 4],
}

impl ShapeContour {
    /// Shorthand constructor for [`Self::SteppedDecoZiggurat`].
    #[must_use]
    pub const fn stepped_ziggurat(steps: u8, step_inset_px: f32) -> Self {
        Self::SteppedDecoZiggurat {
            steps,
            step_inset_px,
        }
    }

    /// Shorthand constructor for a classic `n = 4.0` [`Self::Squircle`].
    #[must_use]
    pub const fn squircle(radius_px: f32) -> Self {
        Self::Squircle {
            radius_px,
            power: 4.0,
        }
    }

    /// Shorthand constructor for [`Self::AsymmetricCutCard`] with explicit `[tl, tr, br, bl]` bevels.
    #[must_use]
    pub const fn asymmetric_cut(
        cut_tl_px: f32,
        cut_tr_px: f32,
        cut_br_px: f32,
        cut_bl_px: f32,
    ) -> Self {
        Self::AsymmetricCutCard {
            cut_tl_px,
            cut_tr_px,
            cut_br_px,
            cut_bl_px,
        }
    }

    /// Opposite-corner diagonal cut card (`top-right` + `bottom-left` chamfered, `top-left` + `bottom-right` sharp).
    #[must_use]
    pub const fn diagonal_dossier(cut_px: f32) -> Self {
        Self::AsymmetricCutCard {
            cut_tl_px: 0.0,
            cut_tr_px: cut_px,
            cut_br_px: 0.0,
            cut_bl_px: cut_px,
        }
    }

    /// Directional chevron callout banner (`point_px > 0.0` points right, `< 0.0` points left).
    #[must_use]
    pub const fn chevron_banner(point_px: f32, tail_notch_px: f32, radius_px: f32) -> Self {
        Self::ChevronBanner {
            point_px,
            tail_notch_px,
            radius_px,
        }
    }

    /// Circular ring arc with smooth semicircular pill end-caps.
    #[must_use]
    pub const fn rounded_arc(inner_r_ratio: f32, start_rad: f32, sweep_rad: f32) -> Self {
        Self::RoundedArc {
            inner_r_ratio,
            start_rad,
            sweep_rad,
        }
    }

    /// Returns the stable numeric shader tag (`0..=15`) for this contour variant.
    #[must_use]
    pub const fn shader_kind_id(self) -> u32 {
        match self {
            Self::Rect => 0,
            Self::RoundedRect { .. } => 1,
            Self::Pill => 2,
            Self::Circle => 3,
            Self::SlantedParallelogram { .. } => 4,
            Self::SteppedDecoZiggurat { .. } => 5,
            Self::ChamferedOctagon { .. } => 6,
            Self::SunburstArch { .. } => 7,
            Self::TicketNotch { .. } => 8,
            Self::AnnularSector { .. } => 9,
            Self::HandDrawnRibbon { .. } => 10,
            Self::RegularStar { .. } => 11,
            Self::Squircle { .. } => 12,
            Self::AsymmetricCutCard { .. } => 13,
            Self::ChevronBanner { .. } => 14,
            Self::RoundedArc { .. } => 15,
        }
    }

    /// Packs this contour into GPU-ready tag + 4-float uniform parameters.
    #[must_use]
    pub fn pack_shader_params(self) -> PackedContourParams {
        let params = match self {
            Self::Rect | Self::Pill | Self::Circle => [0.0, 0.0, 0.0, 0.0],
            Self::RoundedRect { radius_px } => [sanitize_nonneg(radius_px), 0.0, 0.0, 0.0],
            Self::SlantedParallelogram {
                skew_tan,
                radius_px,
            } => [
                sanitize_finite(skew_tan),
                sanitize_nonneg(radius_px),
                0.0,
                0.0,
            ],
            Self::SteppedDecoZiggurat {
                steps,
                step_inset_px,
            } => [f32::from(steps), sanitize_nonneg(step_inset_px), 0.0, 0.0],
            Self::ChamferedOctagon { chamfer_px } => [sanitize_nonneg(chamfer_px), 0.0, 0.0, 0.0],
            Self::SunburstArch {
                arch_height_ratio,
                radius_px,
            } => [
                sanitize_finite(arch_height_ratio),
                sanitize_nonneg(radius_px),
                0.0,
                0.0,
            ],
            Self::TicketNotch {
                notch_radius_px,
                radius_px,
            } => [
                sanitize_nonneg(notch_radius_px),
                sanitize_nonneg(radius_px),
                0.0,
                0.0,
            ],
            Self::AnnularSector {
                inner_r_ratio,
                start_rad,
                sweep_rad,
                gap_px,
            } => [
                sanitize_finite(inner_r_ratio),
                sanitize_finite(start_rad),
                sanitize_finite(sweep_rad),
                sanitize_nonneg(gap_px),
            ],
            Self::HandDrawnRibbon { taper, wave_amp_px } => [
                sanitize_finite(taper),
                sanitize_nonneg(wave_amp_px),
                0.0,
                0.0,
            ],
            Self::RegularStar {
                points,
                inner_ratio,
                radius_px,
            } => [
                f32::from(points),
                sanitize_finite(inner_ratio),
                sanitize_nonneg(radius_px),
                0.0,
            ],
            Self::Squircle { radius_px, power } => {
                [sanitize_nonneg(radius_px), sanitize_finite(power), 0.0, 0.0]
            }
            Self::AsymmetricCutCard {
                cut_tl_px,
                cut_tr_px,
                cut_br_px,
                cut_bl_px,
            } => [
                sanitize_nonneg(cut_tl_px),
                sanitize_nonneg(cut_tr_px),
                sanitize_nonneg(cut_br_px),
                sanitize_nonneg(cut_bl_px),
            ],
            Self::ChevronBanner {
                point_px,
                tail_notch_px,
                radius_px,
            } => [
                sanitize_finite(point_px),
                sanitize_nonneg(tail_notch_px),
                sanitize_nonneg(radius_px),
                0.0,
            ],
            Self::RoundedArc {
                inner_r_ratio,
                start_rad,
                sweep_rad,
            } => [
                sanitize_finite(inner_r_ratio),
                sanitize_finite(start_rad),
                sanitize_finite(sweep_rad),
                0.0,
            ],
        };
        PackedContourParams {
            kind_id: self.shader_kind_id(),
            params,
        }
    }

    /// Computes conservative extra `[left, right, top, bottom]` content clearance in logical
    /// pixels so titlebars and text inside non-rectangular windows/cards stay clear of bevels,
    /// stepped crowns, arches, notches, slants, and chevron points.
    #[must_use]
    pub fn safe_content_padding(self, ref_height_px: f32) -> [f32; 4] {
        let h = sanitize_nonneg(ref_height_px).max(24.0);
        match self {
            Self::Rect
            | Self::AnnularSector { .. }
            | Self::RoundedArc { .. }
            | Self::RegularStar { .. } => [0.0; 4],
            Self::RoundedRect { radius_px } | Self::Squircle { radius_px, .. } => {
                let c = (sanitize_nonneg(radius_px) * 0.25).min(10.0);
                [c, c, 0.0, 0.0]
            }
            Self::Pill => {
                let c = (h * 0.35).min(24.0);
                [c, c, 0.0, 0.0]
            }
            Self::Circle => {
                let c = (h * 0.16).min(36.0);
                [c, c, c, c]
            }
            Self::SlantedParallelogram { skew_tan, .. } => {
                let s = (sanitize_finite(skew_tan).abs().min(1.5) * h * 0.5).min(36.0);
                [s, s, 0.0, 0.0]
            }
            Self::SteppedDecoZiggurat {
                steps,
                step_inset_px,
            } => {
                let n = f32::from(steps.clamp(1, 4));
                let inset_x = (n * sanitize_nonneg(step_inset_px)).min(64.0);
                [inset_x, inset_x, 4.0, 0.0]
            }
            Self::ChamferedOctagon { chamfer_px } => {
                let c = (sanitize_nonneg(chamfer_px) * 0.65).min(32.0);
                [c, c, 2.0, 2.0]
            }
            Self::AsymmetricCutCard {
                cut_tl_px,
                cut_tr_px,
                cut_br_px,
                cut_bl_px,
            } => {
                let l =
                    (sanitize_nonneg(cut_tl_px).max(sanitize_nonneg(cut_bl_px)) * 0.65).min(32.0);
                let r =
                    (sanitize_nonneg(cut_tr_px).max(sanitize_nonneg(cut_br_px)) * 0.65).min(32.0);
                [l, r, 2.0, 2.0]
            }
            Self::SunburstArch {
                arch_height_ratio, ..
            } => {
                let top =
                    (sanitize_finite(arch_height_ratio).clamp(0.05, 0.75) * h * 0.45).min(48.0);
                [8.0, 8.0, top, 0.0]
            }
            Self::TicketNotch {
                notch_radius_px, ..
            } => {
                let n = sanitize_nonneg(notch_radius_px).min(32.0);
                [n, n, 0.0, 0.0]
            }
            Self::HandDrawnRibbon { wave_amp_px, .. } => {
                let w = sanitize_nonneg(wave_amp_px).min(16.0);
                [4.0, 4.0, w, w]
            }
            Self::ChevronBanner {
                point_px,
                tail_notch_px,
                ..
            } => {
                let p = sanitize_finite(point_px);
                let tip = p.abs().min(48.0);
                let tail = sanitize_nonneg(tail_notch_px).min(40.0);
                if p < 0.0 {
                    [tip, tail, 0.0, 0.0]
                } else {
                    [tail, tip, 0.0, 0.0]
                }
            }
        }
    }

    /// Evaluates the exact 2D signed distance in logical pixels for a point centered on the node.
    ///
    /// Returns `<= 0.0` inside or on the contour boundary, `> 0.0` outside, and `f32::INFINITY`
    /// for non-finite inputs or degenerate (`<= 0.0`) dimensions.
    #[must_use]
    pub fn signed_distance(self, local_pos: [f32; 2], size: [f32; 2]) -> f32 {
        let [px, py] = local_pos;
        let [w, h] = size;
        if !px.is_finite() || !py.is_finite() || !w.is_finite() || !h.is_finite() {
            return f32::INFINITY;
        }
        if w <= 0.0 || h <= 0.0 {
            return f32::INFINITY;
        }
        let hx = 0.5 * w;
        let hy = 0.5 * h;
        let max_coord = px.abs().max(py.abs());
        if max_coord > 1e16 && max_coord > hx.max(hy) * 4.0 {
            return fast_hypotf(px, py) - hx.max(hy);
        }
        match self {
            Self::Rect => sd_rounded_box(px, py, hx, hy, 0.0),
            Self::RoundedRect { radius_px } => {
                sd_rounded_box(px, py, hx, hy, sanitize_nonneg(radius_px))
            }
            Self::Pill => sd_rounded_box(px, py, hx, hy, hx.min(hy)),
            Self::Circle => fast_hypotf(px, py) - hx.min(hy),
            Self::SlantedParallelogram {
                skew_tan,
                radius_px,
            } => sd_slanted_parallelogram(px, py, hx, hy, skew_tan, radius_px),
            Self::SteppedDecoZiggurat {
                steps,
                step_inset_px,
            } => sd_stepped_ziggurat(px, py, hx, hy, steps, step_inset_px),
            Self::ChamferedOctagon { chamfer_px } => {
                sd_chamfered_octagon(px, py, hx, hy, chamfer_px)
            }
            Self::SunburstArch {
                arch_height_ratio,
                radius_px,
            } => sd_sunburst_arch(px, py, hx, hy, arch_height_ratio, radius_px),
            Self::TicketNotch {
                notch_radius_px,
                radius_px,
            } => sd_ticket_notch(px, py, hx, hy, notch_radius_px, radius_px),
            Self::AnnularSector {
                inner_r_ratio,
                start_rad,
                sweep_rad,
                gap_px,
            } => sd_annular_sector(
                [px, py],
                [hx, hy],
                inner_r_ratio,
                start_rad,
                sweep_rad,
                gap_px,
            ),
            Self::HandDrawnRibbon { taper, wave_amp_px } => {
                sd_hand_drawn_ribbon(px, py, hx, hy, taper, wave_amp_px)
            }
            Self::RegularStar {
                points,
                inner_ratio,
                radius_px,
            } => sd_regular_star(px, py, hx, hy, points, inner_ratio, radius_px),
            Self::Squircle { radius_px, power } => sd_squircle(px, py, hx, hy, radius_px, power),
            Self::AsymmetricCutCard {
                cut_tl_px,
                cut_tr_px,
                cut_br_px,
                cut_bl_px,
            } => {
                sd_asymmetric_cut_card(px, py, hx, hy, [cut_tl_px, cut_tr_px, cut_br_px, cut_bl_px])
            }
            Self::ChevronBanner {
                point_px,
                tail_notch_px,
                radius_px,
            } => sd_chevron_banner(px, py, hx, hy, point_px, tail_notch_px, radius_px),
            Self::RoundedArc {
                inner_r_ratio,
                start_rad,
                sweep_rad,
            } => sd_rounded_arc([px, py], [hx, hy], inner_r_ratio, start_rad, sweep_rad),
        }
    }

    /// Returns `true` when `local_pos` (centered logical pixels) lies inside or on the contour.
    #[must_use]
    pub fn contains_point(self, local_pos: [f32; 2], size: [f32; 2]) -> bool {
        self.signed_distance(local_pos, size) <= 0.0
    }

    /// Returns `true` when normalized `UV` coordinates in `[0.0, 1.0]^2` lie inside the contour.
    #[must_use]
    pub fn contains_uv(self, uv: [f32; 2], size: [f32; 2]) -> bool {
        let [u, v] = uv;
        let [w, h] = size;
        if !u.is_finite() || !v.is_finite() || !w.is_finite() || !h.is_finite() {
            return false;
        }
        self.contains_point([(u - 0.5) * w, (v - 0.5) * h], size)
    }
}

#[cfg(test)]
mod tests {
    use core::f32::consts::{FRAC_PI_2, PI, TAU};

    use super::*;
    use crate::color::RgbaColor;

    #[test]
    fn all_fifteen_contours_handle_degenerate_and_non_finite_inputs() {
        assert_eq!(core::mem::size_of::<ShapeContour>(), 20);
        let contours = [
            ShapeContour::Rect,
            ShapeContour::RoundedRect { radius_px: 12.0 },
            ShapeContour::Pill,
            ShapeContour::Circle,
            ShapeContour::SlantedParallelogram {
                skew_tan: 0.25,
                radius_px: 6.0,
            },
            ShapeContour::stepped_ziggurat(3, 12.0),
            ShapeContour::ChamferedOctagon { chamfer_px: 14.0 },
            ShapeContour::SunburstArch {
                arch_height_ratio: 0.3,
                radius_px: 8.0,
            },
            ShapeContour::TicketNotch {
                notch_radius_px: 10.0,
                radius_px: 6.0,
            },
            ShapeContour::AnnularSector {
                inner_r_ratio: 0.4,
                start_rad: -FRAC_PI_2,
                sweep_rad: FRAC_PI_2,
                gap_px: 4.0,
            },
            ShapeContour::HandDrawnRibbon {
                taper: 0.35,
                wave_amp_px: 3.0,
            },
            ShapeContour::RegularStar {
                points: 5,
                inner_ratio: 0.42,
                radius_px: 2.0,
            },
            ShapeContour::squircle(18.0),
            ShapeContour::diagonal_dossier(16.0),
            ShapeContour::chevron_banner(18.0, 10.0, 3.0),
        ];

        for (expected_id, contour) in contours.into_iter().enumerate() {
            assert_eq!(contour.shader_kind_id() as usize, expected_id);
            assert!(!contour.contains_point([0.0, 0.0], [0.0, 100.0]));
            assert!(!contour.contains_point([0.0, 0.0], [100.0, -5.0]));
            assert!(!contour.contains_point([f32::NAN, 0.0], [100.0, 100.0]));
            assert!(!contour.contains_point([0.0, f32::INFINITY], [100.0, 100.0]));
            assert!(!contour.contains_uv([f32::NAN, 0.5], [100.0, 100.0]));
            let pad = contour.safe_content_padding(32.0);
            assert!(pad.iter().all(|v| v.is_finite() && *v >= 0.0));
        }
    }

    #[test]
    fn slanted_ziggurat_squircle_octagon_arch_ticket_ribbon_star_and_annular_geometry() {
        let slant = ShapeContour::SlantedParallelogram {
            skew_tan: 0.45,
            radius_px: 4.0,
        };
        assert!(slant.contains_point([0.0, 0.0], [200.0, 60.0]));
        assert!(!slant.contains_point([-96.0, -26.0], [200.0, 60.0]));
        assert!(slant.contains_point([72.0, -20.0], [200.0, 60.0]));

        let zig = ShapeContour::stepped_ziggurat(3, 18.0);
        assert!(zig.contains_point([0.0, -55.0], [240.0, 120.0]));
        assert!(zig.contains_point([110.0, 50.0], [240.0, 120.0]));
        assert!(!zig.contains_point([110.0, -55.0], [240.0, 120.0]));

        let sq = ShapeContour::squircle(24.0);
        assert!(sq.contains_point([0.0, 0.0], [100.0, 100.0]));
        assert!(!sq.contains_point([49.0, 49.0], [100.0, 100.0]));

        let oct = ShapeContour::ChamferedOctagon { chamfer_px: 20.0 };
        assert!(oct.contains_point([0.0, 0.0], [120.0, 80.0]));
        assert!(!oct.contains_point([59.0, 39.0], [120.0, 80.0]));

        let arch = ShapeContour::SunburstArch {
            arch_height_ratio: 0.35,
            radius_px: 6.0,
        };
        assert!(arch.contains_point([0.0, -58.0], [120.0, 120.0]));
        assert!(!arch.contains_point([58.0, -58.0], [120.0, 120.0]));

        let ticket = ShapeContour::TicketNotch {
            notch_radius_px: 14.0,
            radius_px: 8.0,
        };
        assert!(ticket.contains_point([0.0, 0.0], [160.0, 80.0]));
        assert!(!ticket.contains_point([78.0, 0.0], [160.0, 80.0]));

        let star = ShapeContour::RegularStar {
            points: 5,
            inner_ratio: 0.42,
            radius_px: 1.0,
        };
        assert!(star.contains_point([0.0, -45.0], [100.0, 100.0]));
        let valley = -FRAC_PI_2 + PI / 5.0;
        assert!(!star.contains_point([38.0 * valley.cos(), 38.0 * valley.sin()], [100.0, 100.0]));

        let ribbon = ShapeContour::HandDrawnRibbon {
            taper: 0.25,
            wave_amp_px: 2.5,
        };
        assert!(ribbon.contains_point([0.0, 0.0], [200.0, 36.0]));
        assert!(!ribbon.contains_point([0.0, 22.0], [200.0, 36.0]));

        // 8-wedge non-overlapping partition test
        let size = [240.0, 240.0];
        let sweep = TAU / 8.0;
        let slices: alloc::vec::Vec<ShapeContour> = (0_u8..8)
            .map(|idx| {
                let c = -FRAC_PI_2 + f32::from(idx) * sweep;
                ShapeContour::AnnularSector {
                    inner_r_ratio: 0.38,
                    start_rad: c - 0.5 * sweep,
                    sweep_rad: sweep,
                    gap_px: 4.0,
                }
            })
            .collect();
        let mut covered = 0_usize;
        for step in 0..720_u16 {
            let a = f32::from(step) * TAU / 720.0;
            let p = [82.0 * a.cos(), 82.0 * a.sin()];
            let hits = slices.iter().filter(|s| s.contains_point(p, size)).count();
            assert!(hits <= 1);
            covered += hits;
        }
        assert!(covered > 650);
    }

    #[test]
    fn asymmetric_cut_card_chevron_banner_and_edge_fade_geometry() {
        // Diagonal dossier: top-left & bottom-right stay sharp, top-right & bottom-left chamfered!
        let dossier = ShapeContour::diagonal_dossier(22.0);
        assert!(dossier.contains_point([-58.0, -38.0], [120.0, 80.0]));
        assert!(dossier.contains_point([58.0, 38.0], [120.0, 80.0]));
        assert!(!dossier.contains_point([58.0, -38.0], [120.0, 80.0]));
        assert!(!dossier.contains_point([-58.0, 38.0], [120.0, 80.0]));
        // Interior signed distance is C0-continuous across x = 0 and y = 0
        let d_left = dossier.signed_distance([-0.05, -20.0], [120.0, 80.0]);
        let d_right = dossier.signed_distance([0.05, -20.0], [120.0, 80.0]);
        assert!((d_left - d_right).abs() < 0.25);

        // Right-pointing chevron banner with tail V-notch
        let chevron = ShapeContour::chevron_banner(20.0, 12.0, 2.0);
        assert!(chevron.contains_point([0.0, 0.0], [200.0, 48.0]));
        assert!(chevron.contains_point([98.0, 0.0], [200.0, 48.0]));
        assert!(!chevron.contains_point([96.0, -21.0], [200.0, 48.0]));
        assert!(!chevron.contains_point([-96.0, 0.0], [200.0, 48.0]));
        assert!(chevron.contains_point([-96.0, -20.0], [200.0, 48.0]));

        // Left-pointing chevron mirrors cleanly
        let chevron_left = ShapeContour::chevron_banner(-20.0, 12.0, 2.0);
        assert!(chevron_left.contains_point([-98.0, 0.0], [200.0, 48.0]));
        assert!(!chevron_left.contains_point([-96.0, -21.0], [200.0, 48.0]));
        assert!(!chevron_left.contains_point([96.0, 0.0], [200.0, 48.0]));

        // Directional edge fade & opaque promotion
        let fade = EdgeFadeSpec::fade_right(0.4);
        assert!(fade.is_active());
        assert!((fade.eval_alpha([0.1, 0.5]) - 1.0).abs() < 1e-5);
        assert!((fade.eval_alpha([0.6, 0.5]) - 1.0).abs() < 1e-5);
        assert!((fade.eval_alpha([0.8, 0.5]) - 0.5).abs() < 1e-4);
        assert!(fade.eval_alpha([1.0, 0.5]).abs() < 1e-5);

        let translucent = StylizedSurfaceSpec::from_contour(dossier)
            .with_fill(RgbaColor::new(0.1, 0.1, 0.2, 0.72))
            .with_edge_fade(fade);
        let opaque = translucent.into_opaque();
        assert_eq!(opaque.fill.map(|c| c.a), Some(1.0));
        assert!(!opaque.edge_fade.is_active());
    }

    #[test]
    fn focus_ring_radius_px_clamps_chamfers_avoids_overflow_and_skips_non_box_contours() {
        assert_eq!(ShapeContour::Rect.focus_ring_radius_px(40.0), Some(0.0));
        assert_eq!(ShapeContour::Pill.focus_ring_radius_px(36.0), Some(18.0));
        assert_eq!(ShapeContour::Circle.focus_ring_radius_px(36.0), Some(18.0));
        assert_eq!(
            ShapeContour::RoundedRect { radius_px: 100.0 }.focus_ring_radius_px(36.0),
            Some(18.0)
        );
        assert_eq!(
            ShapeContour::ChamferedOctagon { chamfer_px: 16.0 }.focus_ring_radius_px(40.0),
            Some(8.0)
        );
        assert_eq!(
            ShapeContour::ChamferedOctagon { chamfer_px: 120.0 }.focus_ring_radius_px(36.0),
            Some(18.0)
        );
        assert_eq!(
            ShapeContour::asymmetric_cut(f32::MAX, f32::MAX, f32::MAX, f32::MAX)
                .focus_ring_radius_px(36.0),
            Some(18.0)
        );
        let unbounded_max = ShapeContour::asymmetric_cut(f32::MAX, f32::MAX, f32::MAX, f32::MAX)
            .focus_ring_radius_px(0.0);
        assert!(unbounded_max.is_some_and(f32::is_finite));
        assert_eq!(
            ShapeContour::asymmetric_cut(f32::NAN, -10.0, f32::INFINITY, 16.0)
                .focus_ring_radius_px(40.0),
            Some(2.0)
        );

        for non_box in [
            ShapeContour::SlantedParallelogram {
                skew_tan: 0.25,
                radius_px: 6.0,
            },
            ShapeContour::stepped_ziggurat(3, 6.0),
            ShapeContour::SunburstArch {
                arch_height_ratio: 0.3,
                radius_px: 4.0,
            },
            ShapeContour::AnnularSector {
                inner_r_ratio: 0.4,
                start_rad: 0.0,
                sweep_rad: 1.0,
                gap_px: 2.0,
            },
            ShapeContour::HandDrawnRibbon {
                taper: 0.1,
                wave_amp_px: 2.0,
            },
            ShapeContour::RegularStar {
                points: 5,
                inner_ratio: 0.5,
                radius_px: 2.0,
            },
            ShapeContour::chevron_banner(12.0, 6.0, 2.0),
            ShapeContour::RoundedArc {
                inner_r_ratio: 0.5,
                start_rad: 0.0,
                sweep_rad: 1.5,
            },
        ] {
            assert_eq!(non_box.focus_ring_radius_px(40.0), None);
        }
    }
}
