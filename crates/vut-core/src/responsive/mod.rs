//! Responsive viewports, foldable hinges, safe areas, auto-fit grids, fluid `rem`, and portal placement.

pub mod fold_and_grid;

pub use fold_and_grid::{
    DisplayFold, FoldAxis, FoldPosture, MAX_RESPONSIVE_GRID_COLUMNS, ResponsiveColumns,
    VIEWPORT_HYSTERESIS_DP, ViewportBreakpointState, split_viewport_around_fold,
};
use serde::{Deserialize, Serialize};

const DEFAULT_BASE_REM_PX: f32 = 16.0;
const MIN_REM_PX: f32 = 10.0;
const MAX_REM_PX: f32 = 36.0;
const REM_QUANT_STEP: f32 = 2.0; // 0.5 px increments to avoid font-atlas thrashing
const CONTAINER_HYSTERESIS_PX: f32 = 4.0;
const DEFAULT_PORTAL_MARGIN_PX: f32 = 8.0;

/// Responsive horizontal breakpoint class (Material / HIG / desktop / ultrawide unified).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub enum WidthClass {
    /// `< 600 dp`: phones in portrait, embedded panels, narrow split panes.
    Compact,
    /// `600..840 dp`: foldables, small tablets, phones in landscape.
    Medium,
    /// `840..1200 dp`: tablets in landscape, handheld PCs, small laptops.
    Expanded,
    /// `1200..1600 dp`: standard desktop monitors.
    #[default]
    Large,
    /// `>= 1600 dp`: ultrawide / 4K studio & game viewports.
    UltraWide,
}

impl WidthClass {
    /// Classifies a logical viewport width in `dp`/`px`.
    #[must_use]
    pub const fn from_width(width_dp: f32) -> Self {
        if width_dp < 600.0 {
            Self::Compact
        } else if width_dp < 840.0 {
            Self::Medium
        } else if width_dp < 1200.0 {
            Self::Expanded
        } else if width_dp < 1600.0 {
            Self::Large
        } else {
            Self::UltraWide
        }
    }
}

/// Responsive vertical breakpoint class (distinguishes short mobile landscape from desktop).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub enum HeightClass {
    /// `< 480 dp`: phones in landscape (`844x390`), compact HUD bars.
    Short,
    /// `480..900 dp`: standard tablets, laptops, 720p/1080p at 125–150%.
    #[default]
    Medium,
    /// `>= 900 dp`: tall portrait phones/tablets and large desktop displays.
    Tall,
}

impl HeightClass {
    /// Classifies a logical viewport height in `dp`/`px`.
    #[must_use]
    pub const fn from_height(height_dp: f32) -> Self {
        if height_dp < 480.0 {
            Self::Short
        } else if height_dp < 900.0 {
            Self::Medium
        } else {
            Self::Tall
        }
    }
}

/// Viewport orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Orientation {
    /// Height exceeds width.
    Portrait,
    /// Width exceeds height.
    #[default]
    Landscape,
    /// Aspect ratio within `5%` of `1:1`.
    Square,
}

/// Ergonomic density & touch-target scale mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DensityMode {
    /// Automatically chooses `Touch` for touch input and `Standard` for pointer input.
    #[default]
    Auto,
    /// High-density IDE/studio chrome (`28 dp` controls).
    Compact,
    /// Balanced desktop/web/game controls (`36 dp`).
    Standard,
    /// Roomy controls (`40 dp`).
    Comfortable,
    /// Touch-ergonomic controls (`>= 48 dp` hit area, `>= 8 dp` target separation).
    Touch,
}

/// Safe-area insets in logical pixels (notch, cutout, rounded corners, home indicator, TV overscan).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SafeAreaInsets {
    /// Top inset (status bar / notch / Dynamic Island).
    pub top: f32,
    /// Right inset (landscape cutout / thumb pad).
    pub right: f32,
    /// Bottom inset (home gesture bar / bottom safe margin).
    pub bottom: f32,
    /// Left inset (landscape cutout / thumb pad).
    pub left: f32,
}

impl SafeAreaInsets {
    /// Zero insets.
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };

    /// Uniform TV / console title-safe overscan (`5%` of viewport dimensions).
    #[must_use]
    pub const fn tv_overscan(width: f32, height: f32) -> Self {
        let h = if width.is_finite() && width > 0.0 {
            width * 0.05
        } else {
            0.0
        };
        let v = if height.is_finite() && height > 0.0 {
            height * 0.05
        } else {
            0.0
        };
        Self {
            top: v,
            right: h,
            bottom: v,
            left: h,
        }
    }
}

/// Virtual on-screen keyboard occlusion inset (mobile & tablet web/native IME).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SoftwareKeyboardInset {
    /// Occluded bottom height in logical pixels (`0.0` when hidden).
    pub height_px: f32,
    /// `true` while the OS keyboard animation is in flight.
    pub animating: bool,
}

/// Unified per-camera responsive metrics snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewportMetrics {
    /// Logical width and height (`[w, h]`) in `dp`/`px`.
    pub logical_size: [f32; 2],
    /// Physical framebuffer width and height (`[w, h]`).
    pub physical_size: [u32; 2],
    /// `HiDPI` display scale factor (`1.0`, `1.5`, `2.0`, `3.0`, etc.).
    pub scale_factor: f32,
    /// Active runtime UI scale multiplier (`UiScale`, default `1.0`); `logical_size` already
    /// reflects effective `window_logical / ui_scale` real estate.
    pub ui_scale: f32,
    /// Horizontal size class (derived from effective `logical_size[0]`).
    pub width_class: WidthClass,
    /// Vertical size class (derived from effective `logical_size[1]`).
    pub height_class: HeightClass,
    /// Portrait / Landscape / Square orientation.
    pub orientation: Orientation,
    /// Hardware / OS safe-area insets (in effective logical `dp`).
    pub safe_area: SafeAreaInsets,
    /// Active soft keyboard inset (in effective logical `dp`).
    pub keyboard: SoftwareKeyboardInset,
    /// Optional foldable display crease or dual-screen hinge descriptor.
    #[serde(default)]
    pub fold: Option<DisplayFold>,
}

impl Default for ViewportMetrics {
    fn default() -> Self {
        Self::from_logical(1280.0, 720.0, 1.0)
    }
}

impl ViewportMetrics {
    /// Constructs sanitized viewport metrics from logical dimensions and `HiDPI` scale factor.
    #[must_use]
    pub fn from_logical(width: f32, height: f32, scale_factor: f32) -> Self {
        Self::from_window_scaled(width, height, scale_factor, 1.0)
    }

    /// Constructs viewport metrics accounting for both OS `HiDPI` `scale_factor` and user/app
    /// `ui_scale` (`0.25..=4.0`), classifying breakpoints by true usable UI real estate
    /// (`[width / ui_scale, height / ui_scale]`) while preserving exact `physical_size`.
    #[must_use]
    pub fn from_window_scaled(
        window_logical_w: f32,
        window_logical_h: f32,
        scale_factor: f32,
        ui_scale: f32,
    ) -> Self {
        let raw_w = if window_logical_w.is_finite() && window_logical_w > 1.0 {
            window_logical_w
        } else {
            1.0
        };
        let raw_h = if window_logical_h.is_finite() && window_logical_h > 1.0 {
            window_logical_h
        } else {
            1.0
        };
        let sf = if scale_factor.is_finite() && scale_factor > 0.1 {
            scale_factor
        } else {
            1.0
        };
        let us = if ui_scale.is_finite() && ui_scale > 0.1 {
            ui_scale.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let w = (raw_w / us).max(1.0);
        let h = (raw_h / us).max(1.0);
        let ratio = w / h;
        let orientation = if (ratio - 1.0).abs() <= 0.05 {
            Orientation::Square
        } else if w > h {
            Orientation::Landscape
        } else {
            Orientation::Portrait
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "Logical dimensions and scale factor are strictly positive finite values"
        )]
        let physical_size = [(raw_w * sf + 0.5) as u32, (raw_h * sf + 0.5) as u32];
        Self {
            logical_size: [w, h],
            physical_size,
            scale_factor: sf,
            ui_scale: us,
            width_class: WidthClass::from_width(w),
            height_class: HeightClass::from_height(h),
            orientation,
            safe_area: SafeAreaInsets::ZERO,
            keyboard: SoftwareKeyboardInset::default(),
            fold: None,
        }
    }

    /// Returns the two non-overlapping `[left, top, width, height]` pane rects around an active
    /// foldable crease/hinge (with `extra_gutter_dp` padding), or `None` when unfolded/unhinged.
    #[must_use]
    pub fn split_panes_around_fold(&self, extra_gutter_dp: f32) -> Option<([f32; 4], [f32; 4])> {
        split_viewport_around_fold(self, extra_gutter_dp)
    }

    /// Usable inner rectangle `[left, top, right, bottom]` excluding safe areas and virtual keyboard.
    #[must_use]
    pub fn usable_rect(&self) -> [f32; 4] {
        let left = self.safe_area.left.max(0.0);
        let top = self.safe_area.top.max(0.0);
        let right = (self.logical_size[0] - self.safe_area.right.max(0.0)).max(left + 1.0);
        let bottom_inset = self
            .safe_area
            .bottom
            .max(0.0)
            .max(self.keyboard.height_px.max(0.0));
        let bottom = (self.logical_size[1] - bottom_inset).max(top + 1.0);
        [left, top, right, bottom]
    }

    /// Recommends primary navigation layout mode for this viewport (including foldable posture).
    #[must_use]
    pub const fn adaptive_nav_mode(&self) -> AdaptiveNavMode {
        // An active vertical book-mode fold prefers a compact side rail so the primary destination
        // strip never spans across the physical hinge.
        if let Some(fold) = self.fold
            && matches!(fold.axis, FoldAxis::Vertical)
            && fold.separates_content()
            && !matches!(self.width_class, WidthClass::Compact)
        {
            return AdaptiveNavMode::Rail;
        }
        match (self.width_class, self.height_class) {
            (WidthClass::Compact, HeightClass::Short) | (WidthClass::Medium, _) => {
                AdaptiveNavMode::Rail
            }
            (WidthClass::Compact, _) => AdaptiveNavMode::BottomBar,
            _ => AdaptiveNavMode::Sidebar,
        }
    }

    /// Recommends popover vs. bottom-sheet overlay mode for this viewport & touch modality.
    #[must_use]
    pub const fn adaptive_overlay_mode(&self, is_touch: bool) -> AdaptiveOverlayMode {
        if is_touch && matches!(self.width_class, WidthClass::Compact) {
            AdaptiveOverlayMode::BottomSheet
        } else {
            AdaptiveOverlayMode::AnchoredPopover
        }
    }
}

/// Adaptive primary navigation presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdaptiveNavMode {
    /// Bottom thumb-zone navigation bar (portrait phones).
    BottomBar,
    /// Compact vertical side rail (tablets & landscape phones).
    Rail,
    /// Persistent side navigation drawer/pane (desktop & ultrawide).
    Sidebar,
}

/// Adaptive overlay presentation for `Select`, `ContextMenu`, and pickers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdaptiveOverlayMode {
    /// Cursor/trigger-anchored collision-flipped popover.
    AnchoredPopover,
    /// Safe-area-aware draggable bottom sheet.
    BottomSheet,
}

/// Container-query state with `4 px` deadband hysteresis preventing layout oscillation.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ContainerBreakpoint {
    /// Current resolved width class for this container.
    pub class: WidthClass,
    /// Last observed logical width.
    pub last_width: f32,
}

impl ContainerBreakpoint {
    /// Updates `class` with deadband hysteresis and returns `true` only when the class changed.
    pub fn update(&mut self, width_dp: f32) -> bool {
        if !width_dp.is_finite() || width_dp <= 0.0 {
            return false;
        }
        self.last_width = width_dp;
        let candidate = WidthClass::from_width(width_dp);
        if candidate == self.class {
            return false;
        }
        let boundary = match (self.class, candidate) {
            (WidthClass::Compact, WidthClass::Medium)
            | (WidthClass::Medium, WidthClass::Compact) => 600.0,
            (WidthClass::Medium, WidthClass::Expanded)
            | (WidthClass::Expanded, WidthClass::Medium) => 840.0,
            (WidthClass::Expanded, WidthClass::Large)
            | (WidthClass::Large, WidthClass::Expanded) => 1200.0,
            (WidthClass::Large, WidthClass::UltraWide)
            | (WidthClass::UltraWide, WidthClass::Large) => 1600.0,
            _ => {
                self.class = candidate;
                return true;
            }
        };
        if (width_dp - boundary).abs() >= CONTAINER_HYSTERESIS_PX {
            self.class = candidate;
            true
        } else {
            false
        }
    }
}

/// Computes quantized fluid root `RemSize` (in `0.5 px` steps to prevent font-atlas thrashing)
/// honoring user `text_scale` (`0.75..=2.0`, WCAG 1.4.4 `200%` reflow).
#[must_use]
pub fn compute_fluid_rem_size(viewport: &ViewportMetrics, text_scale: f32) -> f32 {
    let scale = if text_scale.is_finite() {
        text_scale.clamp(0.75, 2.0)
    } else {
        1.0
    };
    let min_dim = viewport.logical_size[0].min(viewport.logical_size[1]);
    // Keep standard mobile/tablet/desktop viewports (>= 360 dp) at exact `1.0x` (`16 px`) root
    // so every role (`0.75=12`, `0.8125=13`, `0.875=14`, `1.0=16`, `1.25=20`) lands on an exact
    // integer pixel height for maximum glyph-hinting sharpness.
    let viewport_factor = if min_dim < 340.0 {
        0.9375
    } else if min_dim >= 1600.0 {
        1.0625
    } else {
        1.0
    };
    let raw = (DEFAULT_BASE_REM_PX * viewport_factor * scale).clamp(MIN_REM_PX, MAX_REM_PX);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "Quantized rem value is clamped within [MIN_REM_PX, MAX_REM_PX], exact in i32 and f32"
    )]
    {
        let q = (raw * REM_QUANT_STEP + 0.5) as i32;
        (q as f32) / REM_QUANT_STEP
    }
}

/// Preferred placement edge for collision-aware portals (`Popover`, `Dropdown`, `Tooltip`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PortalPlacement {
    /// Below anchor.
    #[default]
    Bottom,
    /// Above anchor.
    Top,
    /// Inline-start (left in LTR, right in RTL).
    Start,
    /// Inline-end (right in LTR, left in RTL).
    End,
}

/// Logical anchor rectangle `[left, top, width, height]`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PortalAnchorRect {
    /// Left coordinate in logical px.
    pub left: f32,
    /// Top coordinate in logical px.
    pub top: f32,
    /// Width in logical px.
    pub width: f32,
    /// Height in logical px.
    pub height: f32,
}

/// Computed collision-free portal position, resolved placement side, and maximum safe height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PortalSolution {
    /// Clamped left coordinate in logical px.
    pub left: f32,
    /// Clamped top coordinate in logical px.
    pub top: f32,
    /// Resolved placement side after auto-flipping if preferred side overflowed.
    pub placement: PortalPlacement,
    /// Maximum height before internal scrolling should engage.
    pub max_height: f32,
}

/// Solves collision-free, auto-flipping, safe-area-clamped portal placement.
#[must_use]
pub fn solve_portal_placement(
    anchor: PortalAnchorRect,
    portal_size: [f32; 2],
    preferred: PortalPlacement,
    gap_px: f32,
    viewport: &ViewportMetrics,
    is_rtl: bool,
) -> PortalSolution {
    let [u_left, u_top, u_right, u_bottom] = viewport.usable_rect();
    let min_x = u_left + DEFAULT_PORTAL_MARGIN_PX;
    let min_y = u_top + DEFAULT_PORTAL_MARGIN_PX;
    let max_x = (u_right - DEFAULT_PORTAL_MARGIN_PX).max(min_x + 1.0);
    let max_y = (u_bottom - DEFAULT_PORTAL_MARGIN_PX).max(min_y + 1.0);

    let pw = portal_size[0].max(1.0);
    let ph = portal_size[1].max(1.0);
    let gap = gap_px.max(0.0);

    let space_below = (max_y - (anchor.top + anchor.height + gap)).max(0.0);
    let space_above = ((anchor.top - gap) - min_y).max(0.0);
    let space_right = (max_x - (anchor.left + anchor.width + gap)).max(0.0);
    let space_left = ((anchor.left - gap) - min_x).max(0.0);

    let resolved = match preferred {
        PortalPlacement::Bottom if space_below < ph && space_above > space_below => {
            PortalPlacement::Top
        }
        PortalPlacement::Top if space_above < ph && space_below > space_above => {
            PortalPlacement::Bottom
        }
        PortalPlacement::End => {
            let (primary, alt) = if is_rtl {
                (space_left, space_right)
            } else {
                (space_right, space_left)
            };
            if primary < pw && alt > primary {
                PortalPlacement::Start
            } else {
                PortalPlacement::End
            }
        }
        PortalPlacement::Start => {
            let (primary, alt) = if is_rtl {
                (space_right, space_left)
            } else {
                (space_left, space_right)
            };
            if primary < pw && alt > primary {
                PortalPlacement::End
            } else {
                PortalPlacement::Start
            }
        }
        other => other,
    };

    let (raw_x, raw_y, max_h) = match resolved {
        PortalPlacement::Bottom => (
            anchor.left,
            anchor.top + anchor.height + gap,
            space_below.max(64.0),
        ),
        PortalPlacement::Top => (anchor.left, anchor.top - gap - ph, space_above.max(64.0)),
        PortalPlacement::End if !is_rtl => (
            anchor.left + anchor.width + gap,
            anchor.top,
            (max_y - min_y).max(64.0),
        ),
        PortalPlacement::End => (
            anchor.left - gap - pw,
            anchor.top,
            (max_y - min_y).max(64.0),
        ),
        PortalPlacement::Start if !is_rtl => (
            anchor.left - gap - pw,
            anchor.top,
            (max_y - min_y).max(64.0),
        ),
        PortalPlacement::Start => (
            anchor.left + anchor.width + gap,
            anchor.top,
            (max_y - min_y).max(64.0),
        ),
    };

    let mut clamped_x = raw_x.clamp(min_x, (max_x - pw).max(min_x));
    let mut clamped_y = raw_y.clamp(min_y, (max_y - ph).max(min_y));

    // Keep popovers/dropdowns on the anchor's side of any separating foldable hinge so content
    // never straddles a physical bezel or book/tabletop crease.
    if let Some((pane_a, pane_b)) = viewport.split_panes_around_fold(DEFAULT_PORTAL_MARGIN_PX) {
        let anchor_cx = anchor.left + anchor.width * 0.5;
        let anchor_cy = anchor.top + anchor.height * 0.5;
        let seg = if viewport
            .fold
            .is_some_and(|f| matches!(f.axis, FoldAxis::Vertical))
        {
            if anchor_cx <= pane_a[0] + pane_a[2] + DEFAULT_PORTAL_MARGIN_PX {
                pane_a
            } else {
                pane_b
            }
        } else if anchor_cy <= pane_a[1] + pane_a[3] + DEFAULT_PORTAL_MARGIN_PX {
            pane_a
        } else {
            pane_b
        };
        if pw <= seg[2] {
            clamped_x = clamped_x.clamp(seg[0], (seg[0] + seg[2] - pw).max(seg[0]));
        }
        if ph <= seg[3] {
            clamped_y = clamped_y.clamp(seg[1], (seg[1] + seg[3] - ph).max(seg[1]));
        }
    }

    PortalSolution {
        left: clamped_x,
        top: clamped_y,
        placement: resolved,
        max_height: max_h.min((max_y - min_y).max(64.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_flips_above_keyboard_and_clamps_on_mobile_portrait() {
        let mut vp = ViewportMetrics::from_logical(390.0, 844.0, 3.0);
        vp.safe_area = SafeAreaInsets {
            top: 47.0,
            right: 0.0,
            bottom: 34.0,
            left: 0.0,
        };
        vp.keyboard.height_px = 300.0;
        let anchor = PortalAnchorRect {
            left: 260.0,
            top: 480.0,
            width: 110.0,
            height: 44.0,
        };
        let sol = solve_portal_placement(
            anchor,
            [200.0, 180.0],
            PortalPlacement::Bottom,
            6.0,
            &vp,
            false,
        );
        assert_eq!(sol.placement, PortalPlacement::Top);
        assert!(sol.left + 200.0 <= 390.0);
        assert!(sol.top >= 47.0);
        assert_eq!(
            vp.adaptive_overlay_mode(true),
            AdaptiveOverlayMode::BottomSheet
        );
    }
}
