//! `HiDPI`, [`UiScale`], and `ZoomableView` ([`UiTransform`]) coordinate & hit-slop helpers.

use bevy::{ecs::hierarchy::ChildOf, prelude::*};
use vut_core::PointerIdKey;

use super::TouchGestureArena;

/// Computes the ancestor hierarchy depth of `entity` for deepest-child hit-test tie-breaking.
#[must_use]
pub fn ui_tree_depth(entity: Entity, parents: &Query<'_, '_, &ChildOf>) -> usize {
    let mut depth = 0usize;
    let mut cur = entity;
    while let Ok(parent) = parents.get(cur) {
        depth = depth.saturating_add(1);
        cur = parent.parent();
        if depth >= 128 {
            break;
        }
    }
    depth
}

/// Returns `true` when `node` and `vis` allow a UI widget to receive direct touch input.
#[inline]
#[must_use]
pub fn is_touch_visible(node: Option<&Node>, vis: Option<&InheritedVisibility>) -> bool {
    node.is_none_or(|n| n.display != Display::None) && vis.is_none_or(|iv| iv.get())
}

/// Extracts the [`PointerIdKey`] for a touch [`bevy_picking::pointer::PointerId`].
#[inline]
#[must_use]
pub const fn touch_pointer_key(
    pointer_id: bevy_picking::pointer::PointerId,
) -> Option<PointerIdKey> {
    match pointer_id {
        bevy_picking::pointer::PointerId::Touch(id) => Some(PointerIdKey(id)),
        _ => None,
    }
}

/// Returns `true` when a `PointerClick` from a touch finger should be suppressed because the
/// finger crossed drag slop, was canceled, or was exclusively captured by another widget
/// (such as an enclosing `ScrollView`). Mouse clicks always return `false`.
#[inline]
#[must_use]
pub fn should_suppress_touch_click(
    pointer_id: bevy_picking::pointer::PointerId,
    target: Entity,
    arena: Option<&TouchGestureArena>,
) -> bool {
    let Some(key) = touch_pointer_key(pointer_id) else {
        return false;
    };
    let Some(arena) = arena else {
        return false;
    };
    arena.was_drag_cancelled(key) || arena.is_claimed_by_other(key, target)
}

/// Claims exclusive [`TouchGestureArena`] ownership for a touch drag observer (no-op returning
/// `true` for mouse/pen pointers or when no arena resource is registered).
#[inline]
pub fn claim_touch_drag(
    pointer_id: bevy_picking::pointer::PointerId,
    owner: Entity,
    arena: Option<&mut TouchGestureArena>,
) -> bool {
    let (Some(key), Some(a)) = (touch_pointer_key(pointer_id), arena) else {
        return true;
    };
    a.claim_pointer(key, owner)
}

/// Canonical primary command/shortcut keys across Windows/Linux (`Ctrl`) and macOS/iPadOS (`Cmd`).
pub const PRIMARY_SHORTCUT_KEYS: [KeyCode; 4] = [
    KeyCode::ControlLeft,
    KeyCode::ControlRight,
    KeyCode::SuperLeft,
    KeyCode::SuperRight,
];

/// Returns `true` when either platform primary command modifier (`Ctrl` or macOS `Cmd`) is held.
#[inline]
#[must_use]
pub fn is_primary_shortcut_modifier(keys: &ButtonInput<KeyCode>) -> bool {
    keys.any_pressed(PRIMARY_SHORTCUT_KEYS)
}

/// Returns a sanitized, strictly positive [`UiScale`] factor (`1.0` when absent or non-finite).
#[inline]
#[must_use]
pub fn sanitize_ui_scale(ui_scale: Option<&UiScale>) -> f32 {
    match ui_scale {
        Some(s) if s.0.is_finite() && s.0 > 1.0e-4 => s.0,
        _ => 1.0,
    }
}

/// Computes the world-aligned AABB dimensions of `raw_size` transformed by `gt.matrix2`
/// (`ZoomableView` / `UiTransform` scaling and rotation), fast-pathing `Mat2::IDENTITY` with zero
/// trig or square roots.
#[inline]
#[must_use]
pub fn ui_transform_aabb_size(raw_size: Vec2, gt: &UiGlobalTransform) -> Vec2 {
    let m = gt.matrix2;
    if m == Mat2::IDENTITY {
        return raw_size;
    }
    let abs_m = Mat2::from_cols(m.x_axis.abs(), m.y_axis.abs());
    let out = abs_m * raw_size;
    if out.is_finite() && out.x > 0.0 && out.y > 0.0 {
        out
    } else {
        raw_size
    }
}

/// Returns a sanitized, strictly positive inverse DPI/UI scale factor for `computed` (`1.0` fallback).
#[inline]
#[must_use]
pub const fn safe_inv_scale(computed: &ComputedNode) -> f32 {
    let raw_inv = computed.inverse_scale_factor();
    if raw_inv.is_finite() && raw_inv > f32::EPSILON {
        raw_inv
    } else {
        1.0
    }
}

/// Computes a UI node's UI-scaled logical `(top_left, size)` from its `HiDPI` `ComputedNode` and
/// `UiGlobalTransform` (accounting for `UiTransform` / `ZoomableView` scale and rotation).
#[inline]
#[must_use]
pub fn logical_node_rect(computed: &ComputedNode, gt: &UiGlobalTransform) -> Option<(Vec2, Vec2)> {
    let inv = safe_inv_scale(computed);
    let size = ui_transform_aabb_size(computed.size(), gt) * inv;
    if !size.x.is_finite() || !size.y.is_finite() || size.x <= 0.5 || size.y <= 0.5 {
        return None;
    }
    let center = gt.translation * inv;
    if !center.x.is_finite() || !center.y.is_finite() {
        return None;
    }
    Some((center - size * 0.5, size))
}

/// Computes a UI node's window-logical `(top_left, size)` bounds.
///
/// Matches the coordinate space of `TouchInput::position`, `Touches`,
/// `Window::cursor_position()`, and `PointerDrag::delta` across arbitrary `HiDPI` display scale
/// factors, [`UiScale`] zoom levels, and [`UiTransform`] scales.
#[inline]
#[must_use]
pub fn window_node_rect(
    computed: &ComputedNode,
    gt: &UiGlobalTransform,
    ui_scale: Option<&UiScale>,
) -> Option<(Vec2, Vec2)> {
    let (tl, size) = logical_node_rect(computed, gt)?;
    let s = sanitize_ui_scale(ui_scale);
    Some((tl * s, size * s))
}

/// Tests whether UI-scaled logical `pos` hits a UI node's bounds, optionally expanded by symmetric
/// [`vut_core::HitSlop`] to guarantee at least `min_target_px`.
#[inline]
#[must_use]
pub fn logical_node_contains_with_slop(
    pos: Vec2,
    computed: &ComputedNode,
    gt: &UiGlobalTransform,
    min_target_px: f32,
) -> bool {
    if !pos.x.is_finite() || !pos.y.is_finite() {
        return false;
    }
    let Some((tl, size)) = logical_node_rect(computed, gt) else {
        return false;
    };
    let slop = vut_core::HitSlop::ensure_min_target([size.x, size.y], min_target_px);
    slop.contains_point([tl.x, tl.y, size.x, size.y], [pos.x, pos.y])
}

/// Tests whether window-logical `pos` hits a UI node's bounds with ergonomic hit-slop.
///
/// Evaluates `TouchInput::position` / `Window::cursor_position()` across `HiDPI`, [`UiScale`], and
/// `ZoomableView` transforms, expanding symmetrically to guarantee at least `min_target_px` in
/// window `dp`.
#[inline]
#[must_use]
pub fn window_node_contains_with_slop(
    pos: Vec2,
    computed: &ComputedNode,
    gt: &UiGlobalTransform,
    ui_scale: Option<&UiScale>,
    min_target_px: f32,
) -> bool {
    if !pos.x.is_finite() || !pos.y.is_finite() {
        return false;
    }
    let Some((tl, size)) = window_node_rect(computed, gt, ui_scale) else {
        return false;
    };
    let slop = vut_core::HitSlop::ensure_min_target([size.x, size.y], min_target_px);
    slop.contains_point([tl.x, tl.y, size.x, size.y], [pos.x, pos.y])
}
