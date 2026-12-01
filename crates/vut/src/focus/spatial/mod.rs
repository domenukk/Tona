//! 2D spatial directional focus scoring over live Bevy UI logical bounding boxes.

use bevy::prelude::*;

/// Minimum forward distance along the primary navigation axis (logical px) required for a
/// candidate to lie strictly inside the requested directional half-plane.
const SPATIAL_MIN_PRIMARY_PX: f32 = 1.0;

/// Weight penalizing perpendicular separation relative to primary axis distance when two
/// candidates do not overlap on the cross axis.
const PERP_GAP_PENALTY: f32 = 2.75;

/// Small weight penalizing perpendicular center misalignment even when two rows/columns overlap.
const PERP_CENTER_TIEBREAK_WEIGHT: f32 = 0.25;

/// Cardinal 2D UI focus traversal direction (arrow keys, D-pad, or left thumbstick).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FocusDirection {
    /// Navigate toward smaller screen `Y` (upward).
    Up,
    /// Navigate toward larger screen `Y` (downward).
    Down,
    /// Navigate toward smaller screen `X` (leftward).
    Left,
    /// Navigate toward larger screen `X` (rightward).
    Right,
}

impl FocusDirection {
    /// Returns the unit vector `(dx, dy)` in UI logical coordinates (`+X` right, `+Y` down).
    #[must_use]
    pub const fn ui_unit_vec(self) -> Vec2 {
        match self {
            Self::Up => Vec2::new(0.0, -1.0),
            Self::Down => Vec2::new(0.0, 1.0),
            Self::Left => Vec2::new(-1.0, 0.0),
            Self::Right => Vec2::new(1.0, 0.0),
        }
    }

    /// Classifies a gamepad left-stick vector (`+X` right, `+Y` up) into a cardinal direction
    /// when its magnitude exceeds `deadzone`.
    #[must_use]
    pub fn from_stick(stick: Vec2, deadzone: f32) -> Option<Self> {
        if !stick.x.is_finite() || !stick.y.is_finite() {
            return None;
        }
        let dz = if deadzone.is_finite() {
            deadzone.clamp(0.05, 0.95)
        } else {
            0.45
        };
        if stick.length_squared() < dz * dz {
            return None;
        }
        if stick.x.abs() >= stick.y.abs() {
            Some(if stick.x >= 0.0 {
                Self::Right
            } else {
                Self::Left
            })
        } else {
            Some(if stick.y >= 0.0 { Self::Up } else { Self::Down })
        }
    }
}

/// Logical screen-space bounding rectangle of a focusable UI entity, with optional analytical
/// [`ShapeContour`](vut_core::ShapeContour) hit boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusCandidate {
    /// Candidate widget entity.
    pub entity: Entity,
    /// Center position in logical window pixels (`+X` right, `+Y` down).
    pub center: Vec2,
    /// Non-negative width and height in logical window pixels.
    pub size: Vec2,
    /// Optional analytical 2D `SDF` contour for exact non-rectangular point hit-testing.
    pub contour: Option<vut_core::ShapeContour>,
}

impl FocusCandidate {
    /// Constructs a logical focus candidate from Bevy UI layout components, returning `None`
    /// when coordinates are non-finite or the node has zero laid-out area.
    #[must_use]
    pub fn from_layout(
        entity: Entity,
        computed: &ComputedNode,
        transform: Option<&GlobalTransform>,
        ui_gt: Option<&UiGlobalTransform>,
    ) -> Option<Self> {
        let raw_inv = computed.inverse_scale_factor();
        let inv_scale = if raw_inv.is_finite() && raw_inv > f32::EPSILON {
            raw_inv
        } else {
            1.0
        };
        let raw_size = computed.size() * inv_scale;
        if !raw_size.x.is_finite()
            || !raw_size.y.is_finite()
            || raw_size.x <= 0.0
            || raw_size.y <= 0.0
        {
            return None;
        }
        let center = match transform {
            Some(gt) if *gt != GlobalTransform::IDENTITY => gt.translation().truncate(),
            _ => ui_gt.map(|ut| ut.translation * inv_scale)?,
        };
        if !center.x.is_finite() || !center.y.is_finite() {
            return None;
        }
        Some(Self {
            entity,
            center,
            size: raw_size,
            contour: None,
        })
    }

    /// Attaches an analytical [`ShapeContour`](vut_core::ShapeContour) to this focus candidate.
    #[must_use]
    pub const fn with_contour(mut self, contour: vut_core::ShapeContour) -> Self {
        self.contour = Some(contour);
        self
    }

    /// Returns `true` when `screen_pos` (logical window pixels) falls inside this candidate's
    /// analytical [`ShapeContour`](vut_core::ShapeContour) (or rectangular bounds when `contour` is `None`).
    #[must_use]
    pub fn contains_point(self, screen_pos: Vec2) -> bool {
        if !screen_pos.is_finite() || !self.center.is_finite() || !self.size.is_finite() {
            return false;
        }
        let local = screen_pos - self.center;
        if let Some(contour) = self.contour {
            contour.contains_point([local.x, local.y], [self.size.x, self.size.y])
        } else {
            local.x.abs() <= self.size.x * 0.5 && local.y.abs() <= self.size.y * 0.5
        }
    }
}

/// Selects the most natural focusable neighbor from `origin` along `direction` using console-grade
/// half-plane filtering, edge-to-edge primary distance, and cross-axis overlap scoring.
#[must_use]
pub fn find_best_spatial_target(
    origin: FocusCandidate,
    direction: FocusDirection,
    candidates: &[FocusCandidate],
) -> Option<Entity> {
    if !origin.center.is_finite() || !origin.size.is_finite() {
        return None;
    }
    let (origin_x, origin_y) = (origin.center.x, origin.center.y);
    let (half_w, half_h) = (origin.size.x.max(0.0) * 0.5, origin.size.y.max(0.0) * 0.5);
    let (origin_main, origin_cross, origin_half_main, origin_half_cross, axis_sign, is_vertical) =
        match direction {
            FocusDirection::Up => (origin_y, origin_x, half_h, half_w, -1.0_f32, true),
            FocusDirection::Down => (origin_y, origin_x, half_h, half_w, 1.0_f32, true),
            FocusDirection::Left => (origin_x, origin_y, half_w, half_h, -1.0_f32, false),
            FocusDirection::Right => (origin_x, origin_y, half_w, half_h, 1.0_f32, false),
        };

    let mut best_entity: Option<Entity> = None;
    let mut best_score = f32::INFINITY;

    for cand in candidates {
        if cand.entity == origin.entity {
            continue;
        }
        let (cand_main, cand_cross, cand_main_len, cand_cross_len) = if is_vertical {
            (cand.center.y, cand.center.x, cand.size.y, cand.size.x)
        } else {
            (cand.center.x, cand.center.y, cand.size.x, cand.size.y)
        };
        if !cand_main.is_finite() {
            continue;
        }
        let primary_center_delta = (cand_main - origin_main) * axis_sign;
        if primary_center_delta < SPATIAL_MIN_PRIMARY_PX {
            continue;
        }
        if !cand_cross.is_finite() || !cand_main_len.is_finite() || !cand_cross_len.is_finite() {
            continue;
        }
        let cand_half_main = cand_main_len.max(0.0) * 0.5;
        let edge_dist = (primary_center_delta - origin_half_main - cand_half_main).max(0.0);
        let primary_term = if edge_dist > 0.0 {
            edge_dist
        } else {
            primary_center_delta * 0.5
        };
        if primary_term > best_score + f32::EPSILON {
            continue;
        }
        let cand_half_cross = cand_cross_len.max(0.0) * 0.5;
        let perp_center_diff = (cand_cross - origin_cross).abs();
        let perp_gap = (perp_center_diff - origin_half_cross - cand_half_cross).max(0.0);
        let score = primary_term
            + perp_gap * PERP_GAP_PENALTY
            + perp_center_diff * PERP_CENTER_TIEBREAK_WEIGHT;
        if !score.is_finite() {
            continue;
        }

        let is_better = match best_entity {
            None => true,
            Some(cur_best) => {
                score < best_score
                    || ((score - best_score).abs() <= f32::EPSILON
                        && cand.entity.to_bits() < cur_best.to_bits())
            }
        };
        if is_better {
            best_entity = Some(cand.entity);
            best_score = score;
        }
    }

    best_entity
}
