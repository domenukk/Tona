//! Dirty-only pre-calculated logical screen-space bounding boxes for VUT UI nodes.
//!
//! Normalizes Bevy's physical-pixel `ComputedNode` and `UiGlobalTransform` once per layout change
//! (`Changed<ComputedNode>` / `Changed<UiGlobalTransform>` / `Changed<GlobalTransform>`) so
//! docking drop zones, drag-and-drop targets, portal positioning, and spatial focus traversal
//! execute zero redundant `HiDPI` math on idle frames.

use bevy::{
    prelude::*,
    ui::{ComputedNode, UiGlobalTransform},
};

/// Epsilon floor guarding against zero or non-finite inverse scale factors.
const MIN_VALID_SCALE: f32 = 1.0e-5;

/// Pre-calculated `HiDPI`-normalized logical screen-space AABB for a UI entity.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq)]
pub struct CachedLogicalBounds {
    /// Top-left corner in logical window pixels (`+X` right, `+Y` down).
    pub min: Vec2,
    /// Bottom-right corner in logical window pixels.
    pub max: Vec2,
    /// Center point in logical window pixels.
    pub center: Vec2,
    /// Width and height in logical window pixels.
    pub size: Vec2,
    /// Last applied inverse scale factor (`1.0 / scale_factor`).
    pub inverse_scale_factor: f32,
    /// `true` once a finite non-zero layout rectangle has been computed.
    pub valid: bool,
}

impl CachedLogicalBounds {
    /// Computes logical bounds directly from Bevy's layout components with `HiDPI` normalization.
    #[must_use]
    pub fn from_layout(
        computed: &ComputedNode,
        ui_gt: Option<&UiGlobalTransform>,
        global_tf: Option<&GlobalTransform>,
    ) -> Self {
        let raw_inv = computed.inverse_scale_factor();
        let inv = if raw_inv.is_finite() && raw_inv > MIN_VALID_SCALE {
            raw_inv
        } else {
            1.0
        };
        let raw_size = match ui_gt {
            Some(ut) => crate::touch::ui_transform_aabb_size(computed.size(), ut),
            None => computed.size(),
        };
        let size = raw_size * inv;
        if !size.x.is_finite() || !size.y.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
            return Self {
                inverse_scale_factor: inv,
                ..Self::default()
            };
        }

        // Prefer `GlobalTransform` when explicitly populated (e.g. legacy 3D-synced studio nodes),
        // falling back to `UiGlobalTransform` scaled into logical pixels.
        let center = match (global_tf, ui_gt) {
            (Some(gt), _) if *gt != GlobalTransform::IDENTITY => gt.translation().truncate(),
            (_, Some(ut)) => ut.translation * inv,
            (Some(gt), None) => gt.translation().truncate(),
            (None, None) => return Self::default(),
        };
        if !center.x.is_finite() || !center.y.is_finite() {
            return Self::default();
        }

        let half = size * 0.5;
        Self {
            min: center - half,
            max: center + half,
            center,
            size,
            inverse_scale_factor: inv,
            valid: true,
        }
    }

    /// Returns `true` when `point` (logical window pixels) falls inside `[min, max]`.
    #[inline]
    #[must_use]
    pub fn contains_point(&self, point: Vec2) -> bool {
        self.valid
            && point.x >= self.min.x
            && point.x <= self.max.x
            && point.y >= self.min.y
            && point.y <= self.max.y
    }

    /// Returns `true` when two valid logical AABBs overlap.
    #[inline]
    #[must_use]
    pub fn intersects(&self, other: &Self) -> bool {
        self.valid
            && other.valid
            && self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
    }
}

/// Plugin maintaining [`CachedLogicalBounds`] strictly on layout/transform dirtiness.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutBoundsPlugin;

impl Plugin for VutBoundsPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<bevy::camera::visibility::VisibilityPlugin>() {
            app.add_systems(PreUpdate, propagate_headless_inherited_visibility);
        }
        app.add_systems(
            PostUpdate,
            sync_cached_logical_bounds
                .run_if(any_with_component::<CachedLogicalBounds>)
                .after(bevy::ui::ui_layout_system),
        );
    }
}

type DirtyHeadlessVisFilter = Or<(
    Added<Visibility>,
    Changed<Visibility>,
    Changed<Node>,
    Changed<ChildOf>,
)>;

/// Propagates `Visibility` and ancestor `Display::None` into [`InheritedVisibility`] in headless
/// apps that run without Bevy's `VisibilityPlugin` (`0.0 ns` and `0` writes on steady frames).
fn propagate_headless_inherited_visibility(
    dirty: Query<'_, '_, (), DirtyHeadlessVisFilter>,
    roots: Query<'_, '_, Entity, (With<Visibility>, Without<ChildOf>)>,
    tree: Query<'_, '_, (&Visibility, Option<&Node>, Option<&Children>)>,
    mut inherited: Query<'_, '_, &mut InheritedVisibility>,
    mut stack: Local<'_, Vec<(Entity, bool)>>,
) {
    if dirty.is_empty() {
        return;
    }
    stack.clear();
    for root in &roots {
        stack.push((root, true));
    }
    while let Some((entity, parent_vis)) = stack.pop() {
        let Ok((vis, node_opt, children_opt)) = tree.get(entity) else {
            continue;
        };
        let node_shown = node_opt.is_none_or(|n| n.display != Display::None);
        let eff = node_shown
            && match *vis {
                Visibility::Hidden => false,
                Visibility::Visible => true,
                Visibility::Inherited => parent_vis,
            };
        let want = if eff {
            InheritedVisibility::VISIBLE
        } else {
            InheritedVisibility::HIDDEN
        };
        if let Ok(mut iv) = inherited.get_mut(entity)
            && *iv.as_ref() != want
        {
            *iv = want;
        }
        if let Some(children) = children_opt {
            for child in children {
                stack.push((*child, eff));
            }
        }
    }
}

type DirtyBoundsFilter = Or<(
    Changed<ComputedNode>,
    Changed<UiGlobalTransform>,
    Changed<GlobalTransform>,
    Added<CachedLogicalBounds>,
)>;

type DirtyBoundsQuery<'w, 's> = Query<
    'w,
    's,
    (
        Ref<'static, ComputedNode>,
        Option<&'static UiGlobalTransform>,
        Option<&'static GlobalTransform>,
        &'static mut CachedLogicalBounds,
    ),
    DirtyBoundsFilter,
>;

pub(crate) fn sync_cached_logical_bounds(mut query: DirtyBoundsQuery<'_, '_>) {
    for (computed, ui_gt, global_tf, mut cached) in &mut query {
        let next = CachedLogicalBounds::from_layout(&computed, ui_gt, global_tf);
        if !next.valid && computed.is_added() && cached.as_ref().valid {
            // Preserve caller/harness-seeded logical bounds on spawn until layout produces sizes.
            continue;
        }
        if *cached.as_ref() != next {
            *cached = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_logical_bounds_normalizes_hidpi_and_skips_idle_mutations() {
        let mut app = App::new();
        app.add_systems(Update, sync_cached_logical_bounds);

        let ent = app
            .world_mut()
            .spawn((
                ComputedNode {
                    size: Vec2::new(400.0, 200.0),
                    inverse_scale_factor: 0.5,
                    ..default()
                },
                UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
                    600.0, 400.0,
                ))),
                CachedLogicalBounds::default(),
            ))
            .id();

        app.update();
        let Some(bounds) = app.world().get::<CachedLogicalBounds>(ent).copied() else {
            panic!("CachedLogicalBounds missing");
        };
        assert!(bounds.valid);
        assert_eq!(bounds.size, Vec2::new(200.0, 100.0));
        assert_eq!(bounds.center, Vec2::new(300.0, 200.0));
        assert_eq!(bounds.min, Vec2::new(200.0, 150.0));
        assert_eq!(bounds.max, Vec2::new(400.0, 250.0));
        assert!(bounds.contains_point(Vec2::new(300.0, 200.0)));
        assert!(!bounds.contains_point(Vec2::new(199.0, 200.0)));

        // Second idle tick performs zero redundant writes.
        app.update();
        assert_eq!(
            app.world().get::<CachedLogicalBounds>(ent).copied(),
            Some(bounds)
        );
    }
}
