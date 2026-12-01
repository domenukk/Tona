//! `#![no_std]` foldable hinge/posture geometry, viewport-level deadband hysteresis, and
//! gap-aware responsive column solvers with zero resize chatter.

use serde::{Deserialize, Serialize};

use super::{HeightClass, ViewportMetrics, WidthClass};

/// Default viewport breakpoint hysteresis deadband (`6 dp`) preventing 1 px resize oscillation.
pub const VIEWPORT_HYSTERESIS_DP: f32 = 6.0;
/// Hysteresis deadband (`4 dp`) around auto-fit grid column transitions.
const GRID_COLUMN_HYSTERESIS_DP: f32 = 4.0;
/// Maximum column count clamped on [`ResponsiveColumns`].
pub const MAX_RESPONSIVE_GRID_COLUMNS: u16 = 16;

/// Physical axis of a foldable display crease or dual-screen hinge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FoldAxis {
    /// Vertical hinge running top-to-bottom (book mode, side-by-side dual panes).
    #[default]
    Vertical,
    /// Horizontal hinge running left-to-right (tabletop / laptop / clamshell posture).
    Horizontal,
}

/// Physical hinge posture reported by a foldable or dual-screen host (Android `FoldingFeature`,
/// Surface/foldable book & tabletop modes, W3C `viewport-segments`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FoldPosture {
    /// Fully unfolded flat tablet canvas (`~180°`).
    #[default]
    Flat,
    /// Partially bent (`~90°–150°`) in book mode (`Vertical`) or tabletop mode (`Horizontal`).
    HalfOpened,
}

/// Logical display fold / hinge descriptor in effective viewport coordinates (`[x, y, w, h]` in `dp`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DisplayFold {
    /// Orientation of the fold line (`Vertical` book vs `Horizontal` tabletop).
    pub axis: FoldAxis,
    /// Current physical hinge angle state.
    pub posture: FoldPosture,
    /// Fold/hinge rectangle `[left, top, width, height]` in effective logical `dp`.
    /// Flexible OLED creases may have `width == 0.0` (or small `12..28 dp` touch-avoidance band).
    pub bounds_px: [f32; 4],
    /// `true` when a physical bezel/hinge masks pixels underneath `bounds_px`.
    pub occluding: bool,
}

impl DisplayFold {
    /// Creates a vertical book-mode fold centered at `x_dp` with `hinge_width_dp` spanning `viewport_h_dp`.
    #[must_use]
    pub const fn vertical(
        x_dp: f32,
        hinge_width_dp: f32,
        viewport_h_dp: f32,
        posture: FoldPosture,
        occluding: bool,
    ) -> Self {
        let x = if x_dp.is_finite() && x_dp > 0.0 {
            x_dp
        } else {
            0.0
        };
        let w = if hinge_width_dp.is_finite() && hinge_width_dp > 0.0 {
            hinge_width_dp
        } else {
            0.0
        };
        let h = if viewport_h_dp.is_finite() && viewport_h_dp > 0.0 {
            viewport_h_dp
        } else {
            0.0
        };
        Self {
            axis: FoldAxis::Vertical,
            posture,
            bounds_px: [x, 0.0, w, h],
            occluding,
        }
    }

    /// Creates a horizontal tabletop-mode fold at `y_dp` with `hinge_height_dp` spanning `viewport_w_dp`.
    #[must_use]
    pub const fn horizontal(
        y_dp: f32,
        hinge_height_dp: f32,
        viewport_w_dp: f32,
        posture: FoldPosture,
        occluding: bool,
    ) -> Self {
        let y = if y_dp.is_finite() && y_dp > 0.0 {
            y_dp
        } else {
            0.0
        };
        let h = if hinge_height_dp.is_finite() && hinge_height_dp > 0.0 {
            hinge_height_dp
        } else {
            0.0
        };
        let w = if viewport_w_dp.is_finite() && viewport_w_dp > 0.0 {
            viewport_w_dp
        } else {
            0.0
        };
        Self {
            axis: FoldAxis::Horizontal,
            posture,
            bounds_px: [0.0, y, w, h],
            occluding,
        }
    }

    /// Returns `true` when UI panes and popovers should split cleanly across this fold
    /// (always `true` when `occluding` or `HalfOpened`, or when a non-zero hinge band is reported).
    #[must_use]
    pub const fn separates_content(self) -> bool {
        self.occluding
            || matches!(self.posture, FoldPosture::HalfOpened)
            || match self.axis {
                FoldAxis::Vertical => self.bounds_px[2] > 0.5,
                FoldAxis::Horizontal => self.bounds_px[3] > 0.5,
            }
    }

    /// Scales all logical `bounds_px` coordinates by `1.0 / ui_scale` when `UiScale != 1.0`.
    #[must_use]
    pub fn scaled_by_inv_ui_scale(self, inv_ui_scale: f32) -> Self {
        let s = if inv_ui_scale.is_finite() && inv_ui_scale > 0.0 {
            inv_ui_scale
        } else {
            1.0
        };
        let [x, y, w, h] = self.bounds_px;
        Self {
            bounds_px: [x * s, y * s, w * s, h * s],
            ..self
        }
    }
}

/// Computes the two usable `[left, top, width, height]` content segments on either side of an
/// active [`DisplayFold`], reserving at least `extra_gutter_dp` around the crease.
///
/// Returns `None` when no separating fold exists or either resulting pane would be `< 120 dp`.
#[must_use]
pub fn split_viewport_around_fold(
    viewport: &ViewportMetrics,
    extra_gutter_dp: f32,
) -> Option<([f32; 4], [f32; 4])> {
    let fold = viewport.fold?;
    if !fold.separates_content() {
        return None;
    }
    let gutter = if extra_gutter_dp.is_finite() && extra_gutter_dp > 0.0 {
        extra_gutter_dp
    } else {
        0.0
    };
    let [u_left, u_top, u_right, u_bottom] = viewport.usable_rect();
    let usable_w = (u_right - u_left).max(0.0);
    let usable_h = (u_bottom - u_top).max(0.0);
    let [fx, fy, fw, fh] = fold.bounds_px;

    match fold.axis {
        FoldAxis::Vertical => {
            let p1_right = (fx - gutter).min(u_right);
            let p2_left = (fx + fw.max(0.0) + gutter).max(u_left);
            let w1 = p1_right - u_left;
            let w2 = u_right - p2_left;
            if w1 < 120.0 || w2 < 120.0 {
                return None;
            }
            Some((
                [u_left, u_top, w1, usable_h],
                [p2_left, u_top, w2, usable_h],
            ))
        }
        FoldAxis::Horizontal => {
            let p1_bottom = (fy - gutter).min(u_bottom);
            let p2_top = (fy + fh.max(0.0) + gutter).max(u_top);
            let h1 = p1_bottom - u_top;
            let h2 = u_bottom - p2_top;
            if h1 < 120.0 || h2 < 120.0 {
                return None;
            }
            Some((
                [u_left, u_top, usable_w, h1],
                [u_left, p2_top, usable_w, h2],
            ))
        }
    }
}

/// Deadband hysteresis filter stabilizing viewport [`WidthClass`] and [`HeightClass`] across
/// continuous window drags so `1 px` cursor jitter on class boundaries produces zero layout churn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportBreakpointState {
    initialized: bool,
    /// Stabilized horizontal class.
    pub width_class: WidthClass,
    /// Stabilized vertical class.
    pub height_class: HeightClass,
    /// Half-width deadband in logical `dp` (defaults to [`VIEWPORT_HYSTERESIS_DP`]).
    pub hysteresis_dp: f32,
}

impl Default for ViewportBreakpointState {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewportBreakpointState {
    /// Creates an uninitialized hysteresis tracker snapping immediately on the first observation.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            initialized: false,
            width_class: WidthClass::Large,
            height_class: HeightClass::Medium,
            hysteresis_dp: VIEWPORT_HYSTERESIS_DP,
        }
    }

    /// Resolves hysteresis-stabilized `(WidthClass, HeightClass)` for `(width_dp, height_dp)`.
    pub fn resolve(&mut self, width_dp: f32, height_dp: f32) -> (WidthClass, HeightClass) {
        let raw_w = WidthClass::from_width(width_dp);
        let raw_h = HeightClass::from_height(height_dp);
        if !self.initialized {
            self.initialized = true;
            self.width_class = raw_w;
            self.height_class = raw_h;
            return (raw_w, raw_h);
        }
        let hyst = if self.hysteresis_dp.is_finite() && self.hysteresis_dp >= 0.0 {
            self.hysteresis_dp
        } else {
            0.0
        };
        if raw_w != self.width_class {
            let accept = match adjacent_width_boundary(self.width_class, raw_w) {
                Some(edge) => (width_dp - edge).abs() >= hyst,
                None => true,
            };
            if accept {
                self.width_class = raw_w;
            }
        }
        if raw_h != self.height_class {
            let accept = match adjacent_height_boundary(self.height_class, raw_h) {
                Some(edge) => (height_dp - edge).abs() >= hyst,
                None => true,
            };
            if accept {
                self.height_class = raw_h;
            }
        }
        (self.width_class, self.height_class)
    }
}

pub(super) const fn adjacent_width_boundary(a: WidthClass, b: WidthClass) -> Option<f32> {
    match (a, b) {
        (WidthClass::Compact, WidthClass::Medium) | (WidthClass::Medium, WidthClass::Compact) => {
            Some(600.0)
        }
        (WidthClass::Medium, WidthClass::Expanded) | (WidthClass::Expanded, WidthClass::Medium) => {
            Some(840.0)
        }
        (WidthClass::Expanded, WidthClass::Large) | (WidthClass::Large, WidthClass::Expanded) => {
            Some(1200.0)
        }
        (WidthClass::Large, WidthClass::UltraWide) | (WidthClass::UltraWide, WidthClass::Large) => {
            Some(1600.0)
        }
        _ => None,
    }
}

const fn adjacent_height_boundary(a: HeightClass, b: HeightClass) -> Option<f32> {
    match (a, b) {
        (HeightClass::Short, HeightClass::Medium) | (HeightClass::Medium, HeightClass::Short) => {
            Some(480.0)
        }
        (HeightClass::Medium, HeightClass::Tall) | (HeightClass::Tall, HeightClass::Medium) => {
            Some(900.0)
        }
        _ => None,
    }
}

/// Declarative column-count strategy for responsive multi-column [`Grid`](https://docs.rs/vut) layouts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ResponsiveColumns {
    /// Static column count (`1..=16`).
    Fixed(u16),
    /// CSS `repeat(auto-fit, minmax(min_col_dp, 1fr))`: packs as many equal columns of at least
    /// `min_col_dp` (accounting for exact `col_gap_dp`) as fit inside the container, collapsing
    /// smoothly down to `1` column when dragged narrow.
    AutoFit {
        /// Minimum logical width (`dp`) per column before dropping a column.
        min_col_dp: f32,
        /// Upper bound on columns on ultrawide containers (`1..=16`).
        max_cols: u16,
    },
    /// Explicit column counts per container [`WidthClass`] (e.g. `1` phone, `2` foldable/tablet,
    /// `3` desktop, `4` ultrawide).
    ByClass {
        /// `< 600 dp` (phones, closed fold, narrow sidebars).
        compact: u16,
        /// `600..840 dp` (unfolded foldables, small tablets).
        medium: u16,
        /// `840..1200 dp` (tablets in landscape, small laptops).
        expanded: u16,
        /// `1200..1600 dp` (desktops).
        large: u16,
        /// `>= 1600 dp` (ultrawide / 4K).
        ultra_wide: u16,
    },
}

impl Default for ResponsiveColumns {
    fn default() -> Self {
        Self::Fixed(2)
    }
}

impl ResponsiveColumns {
    /// Creates a container-width auto-fitting rule (`1..=max_cols`).
    #[must_use]
    pub const fn auto_fit(min_col_dp: f32, max_cols: u16) -> Self {
        let min_w = if min_col_dp.is_finite() && min_col_dp >= 48.0 {
            min_col_dp
        } else {
            180.0
        };
        let cap = if max_cols == 0 {
            1
        } else if max_cols > MAX_RESPONSIVE_GRID_COLUMNS {
            MAX_RESPONSIVE_GRID_COLUMNS
        } else {
            max_cols
        };
        Self::AutoFit {
            min_col_dp: min_w,
            max_cols: cap,
        }
    }

    /// Standard adaptive card-grid preset: `1` col phone, `2` tablet/fold, `3` desktop, `4` wide.
    #[must_use]
    pub const fn adaptive_cards() -> Self {
        Self::ByClass {
            compact: 1,
            medium: 2,
            expanded: 3,
            large: 3,
            ultra_wide: 4,
        }
    }

    /// Resolves the active column count (`1..=MAX_RESPONSIVE_GRID_COLUMNS`) with deadband
    /// hysteresis against `prev_cols` (`0` = first layout pass, no deadband).
    #[must_use]
    pub fn resolve(
        self,
        container_width_dp: f32,
        col_gap_dp: f32,
        prev_cols: u16,
        class: WidthClass,
    ) -> u16 {
        match self {
            Self::Fixed(n) => n.clamp(1, MAX_RESPONSIVE_GRID_COLUMNS),
            Self::ByClass {
                compact,
                medium,
                expanded,
                large,
                ultra_wide,
            } => {
                let raw = match class {
                    WidthClass::Compact => compact,
                    WidthClass::Medium => medium,
                    WidthClass::Expanded => expanded,
                    WidthClass::Large => large,
                    WidthClass::UltraWide => ultra_wide,
                };
                raw.clamp(1, MAX_RESPONSIVE_GRID_COLUMNS)
            }
            Self::AutoFit {
                min_col_dp,
                max_cols,
            } => {
                let cap = max_cols.clamp(1, MAX_RESPONSIVE_GRID_COLUMNS);
                if !container_width_dp.is_finite() || container_width_dp <= 1.0 {
                    return prev_cols.clamp(1, cap);
                }
                let min_w = if min_col_dp.is_finite() && min_col_dp >= 32.0 {
                    min_col_dp
                } else {
                    160.0
                };
                let gap = if col_gap_dp.is_finite() && col_gap_dp >= 0.0 {
                    col_gap_dp
                } else {
                    0.0
                };
                let denom = (min_w + gap).max(1.0);
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "Clamped into 1..=MAX_RESPONSIVE_GRID_COLUMNS"
                )]
                let candidate = (((container_width_dp + gap) / denom).clamp(1.0, f32::from(cap))
                    as u16)
                    .clamp(1, cap);

                if prev_cols == 0 || candidate == prev_cols {
                    return candidate;
                }
                // Apply `4 dp` hysteresis around the exact threshold between `prev_cols` and `candidate`
                // so hovering a window resize border never oscillates between `N` and `N + 1` columns.
                if candidate == prev_cols.saturating_add(1) {
                    let needed = f32::from(candidate) * min_w + f32::from(candidate - 1) * gap;
                    if container_width_dp < needed + GRID_COLUMN_HYSTERESIS_DP {
                        return prev_cols;
                    }
                } else if prev_cols == candidate.saturating_add(1) {
                    let keep_threshold =
                        f32::from(prev_cols) * min_w + f32::from(prev_cols - 1) * gap;
                    if container_width_dp > keep_threshold - GRID_COLUMN_HYSTERESIS_DP {
                        return prev_cols;
                    }
                }
                candidate
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        hud::{PowerPacingPolicy, RedrawReason},
        responsive::{AdaptiveNavMode, SafeAreaInsets, ViewportMetrics},
    };

    #[test]
    fn fold_splits_vertical_book_and_horizontal_tabletop_and_handles_edge_cases() {
        let book = DisplayFold::vertical(420.0, 24.0, 1080.0, FoldPosture::HalfOpened, true);
        assert!(book.separates_content());
        let mut book_vp = ViewportMetrics::from_logical(864.0, 1080.0, 2.0);
        book_vp.fold = Some(book);
        let (left, right) = split_viewport_around_fold(&book_vp, 0.0).expect("book split");
        assert_eq!(left, [0.0, 0.0, 420.0, 1080.0]);
        assert_eq!(right, [444.0, 0.0, 420.0, 1080.0]);

        let tabletop = DisplayFold::horizontal(380.0, 20.0, 820.0, FoldPosture::HalfOpened, false);
        assert!(tabletop.separates_content());
        let mut top_vp = ViewportMetrics::from_logical(820.0, 840.0, 2.0);
        top_vp.fold = Some(tabletop);
        let (top, bottom) = split_viewport_around_fold(&top_vp, 0.0).expect("tabletop split");
        assert_eq!(top, [0.0, 0.0, 820.0, 380.0]);
        assert_eq!(bottom, [0.0, 400.0, 820.0, 440.0]);

        // Unobstructed flat crease does not force a two-pane split.
        let flat = DisplayFold::vertical(432.0, 0.0, 1080.0, FoldPosture::Flat, false);
        assert!(!flat.separates_content());
        book_vp.fold = Some(flat);
        assert!(split_viewport_around_fold(&book_vp, 0.0).is_none());

        // Degenerate / non-finite folds never panic or produce invalid panes.
        book_vp.fold = Some(DisplayFold::vertical(
            f32::NAN,
            -10.0,
            f32::INFINITY,
            FoldPosture::HalfOpened,
            true,
        ));
        assert!(split_viewport_around_fold(&book_vp, 0.0).is_none());

        // `ViewportMetrics::split_panes_around_fold` honors safe areas and `from_window_scaled` preserves physical pixels.
        let mut vp = ViewportMetrics::from_window_scaled(900.0, 1200.0, 2.0, 1.5);
        assert_eq!(vp.physical_size, [1800, 2400]);
        assert!((vp.logical_size[0] - 600.0).abs() < 1e-3);
        vp.fold = Some(book.scaled_by_inv_ui_scale(1.0 / 1.5));
        vp.safe_area = SafeAreaInsets {
            top: 20.0,
            right: 10.0,
            bottom: 16.0,
            left: 10.0,
        };
        let (sl, sr) = vp.split_panes_around_fold(0.0).expect("scaled safe split");
        assert!((sl[0] - 10.0).abs() < 1e-3 && (sl[2] - 270.0).abs() < 1e-3);
        assert!((sr[0] - 296.0).abs() < 1e-3 && (sr[2] - 294.0).abs() < 1e-3);
        assert_eq!(vp.adaptive_nav_mode(), AdaptiveNavMode::Rail);
    }

    #[test]
    fn breakpoint_and_auto_fit_grid_hysteresis_prevent_resize_oscillation() {
        let mut bp = ViewportBreakpointState::new();
        assert_eq!(
            bp.resolve(595.0, 475.0),
            (WidthClass::Compact, HeightClass::Short)
        );
        // Sub-6dp jitter across 600 dp / 480 dp stays rock-solid.
        assert_eq!(
            bp.resolve(603.0, 483.0),
            (WidthClass::Compact, HeightClass::Short)
        );
        assert_eq!(
            bp.resolve(607.0, 487.0),
            (WidthClass::Medium, HeightClass::Medium)
        );
        assert_eq!(
            bp.resolve(596.0, 476.0),
            (WidthClass::Medium, HeightClass::Medium)
        );
        assert_eq!(
            bp.resolve(592.0, 472.0),
            (WidthClass::Compact, HeightClass::Short)
        );

        // Multi-class instant jump (e.g. maximize / fold open) commits immediately.
        assert_eq!(
            bp.resolve(1440.0, 960.0),
            (WidthClass::Large, HeightClass::Tall)
        );

        let eval = |r: ResponsiveColumns, w: f32, prev: u16| {
            r.resolve(w, 12.0, prev, WidthClass::from_width(w))
        };
        let rule = ResponsiveColumns::auto_fit(200.0, 4);
        // Exact threshold for 2 cols with 12 dp gap is 200*2 + 12 = 412 dp.
        let c1 = eval(rule, 380.0, 0);
        assert_eq!(c1, 1);
        assert_eq!(
            eval(rule, 414.0, c1),
            1,
            "4 dp upward hysteresis holds 1 col"
        );
        let c2 = eval(rule, 418.0, c1);
        assert_eq!(c2, 2);
        assert_eq!(
            eval(rule, 409.0, c2),
            2,
            "4 dp downward hysteresis holds 2 cols"
        );
        assert_eq!(eval(rule, 405.0, c2), 1);
        assert_eq!(eval(rule, 2400.0, 0), 4, "max_cols cap honored");
        assert_eq!(
            rule.resolve(f32::NAN, f32::NEG_INFINITY, 3, WidthClass::Medium),
            3
        );

        let cards = ResponsiveColumns::adaptive_cards();
        assert_eq!(eval(cards, 390.0, 0), 1);
        assert_eq!(eval(cards, 720.0, 0), 2);
        assert_eq!(eval(cards, 1024.0, 0), 3);
        assert_eq!(eval(cards, 1720.0, 0), 4);

        let ev = PowerPacingPolicy::event_driven();
        assert_eq!(
            ev,
            PowerPacingPolicy::EventDriven {
                settle_frames: 2,
                max_sleep_ms: 60_000,
            }
        );
        assert_eq!(RedrawReason::default(), RedrawReason::Idle);
    }
}
