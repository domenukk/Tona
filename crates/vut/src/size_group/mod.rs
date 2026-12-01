//! Reactive, zero-oscillation cross-subtree size synchronization (`SizeGroupId` / `SizeGroupMember`).
//!
//! Binds widths and/or heights of arbitrary sibling or disjoint UI widgets (such as keybind badges,
//! form labels, toolbar buttons, or HUD telemetry pills) to the largest member's **intrinsic
//! content size**. Because intrinsic size is derived from inner child measurements + container
//! padding/border rather than the outer clamped `min_width`/`min_height`, groups both **grow** and
//! **shrink** reactively in a single layout pass with zero feedback oscillation and zero idle ECS
//! churn.

use core::sync::atomic::{AtomicU64, Ordering};

use bevy::{
    ecs::schedule::common_conditions::any_with_component,
    platform::collections::{HashMap, HashSet},
    prelude::*,
    text::TextLayoutInfo,
};

static NEXT_SIZE_GROUP_ID: AtomicU64 = AtomicU64::new(1);

/// Tolerance in logical pixels below which `Node.min_width` / `Node.min_height` is left untouched
/// to prevent redundant change ticks and sub-pixel layout jitter.
const SIZE_GROUP_EPSILON_PX: f32 = 0.5;

/// Axis or axes equalized across all [`SizeGroupMember`]s sharing a [`SizeGroupId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Reflect)]
#[reflect(Debug, PartialEq, Default)]
pub enum SizeGroupAxis {
    /// Equalize `min_width` across group members (most common for keycaps, form labels, buttons).
    #[default]
    Width,
    /// Equalize `min_height` across group members (useful for card headers and action rows).
    Height,
    /// Equalize both `min_width` and `min_height` across group members.
    Both,
}

impl SizeGroupAxis {
    /// Returns `true` when horizontal width is synced.
    #[inline]
    #[must_use]
    pub const fn syncs_width(self) -> bool {
        matches!(self, Self::Width | Self::Both)
    }

    /// Returns `true` when vertical height is synced.
    #[inline]
    #[must_use]
    pub const fn syncs_height(self) -> bool {
        matches!(self, Self::Height | Self::Both)
    }
}

/// Lightweight (`8 B`, `Copy`) strongly-typed handle identifying a reactive size-equalization group.
///
/// Create once in any builder or `vut!` block via [`SizeGroupId::new`] and pass to
/// [`.size_group(id)`](crate::HasModifier::size_group) or
/// [`KeybindCapture::badge_size_group(id)`](crate::KeybindCapture::badge_size_group).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Debug, PartialEq)]
pub struct SizeGroupId(u64);

impl SizeGroupId {
    /// Allocates a globally unique [`SizeGroupId`] with zero `World` mutation.
    #[must_use]
    pub fn new() -> Self {
        Self(NEXT_SIZE_GROUP_ID.fetch_add(1, Ordering::Relaxed))
    }

    /// Constructs a deterministic [`SizeGroupId`] from an explicit non-zero raw key.
    #[must_use]
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Returns the underlying raw identifier.
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

impl Default for SizeGroupId {
    fn default() -> Self {
        Self::new()
    }
}

/// Component enrolling a UI `Node` entity in reactive cross-widget size synchronization.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Component, Debug, PartialEq)]
pub struct SizeGroupMember {
    /// Group shared by all participating widgets.
    pub group: SizeGroupId,
    /// Axis or axes equalized across the group.
    pub axis: SizeGroupAxis,
}

impl SizeGroupMember {
    /// Enrolls an entity in width equalization for `group`.
    #[must_use]
    pub const fn width(group: SizeGroupId) -> Self {
        Self {
            group,
            axis: SizeGroupAxis::Width,
        }
    }

    /// Enrolls an entity in height equalization for `group`.
    #[must_use]
    pub const fn height(group: SizeGroupId) -> Self {
        Self {
            group,
            axis: SizeGroupAxis::Height,
        }
    }

    /// Enrolls an entity in both width and height equalization for `group`.
    #[must_use]
    pub const fn both(group: SizeGroupId) -> Self {
        Self {
            group,
            axis: SizeGroupAxis::Both,
        }
    }
}

/// Plugin registering [`sync_size_groups`] (strictly idle-gated when no [`SizeGroupMember`] exists).
#[derive(Debug, Default, Clone, Copy)]
pub struct VutSizeGroupPlugin;

impl Plugin for VutSizeGroupPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<SizeGroupAxis>()
            .register_type::<SizeGroupId>()
            .register_type::<SizeGroupMember>()
            .add_systems(
                PostUpdate,
                sync_size_groups
                    .run_if(any_with_component::<SizeGroupMember>)
                    .after(bevy::ui::UiSystems::PostLayout),
            );
    }
}

/// Reusable per-frame scratch buffers for [`sync_size_groups`] (zero steady-state heap allocations).
#[derive(Default, Debug)]
pub struct SizeGroupScratch {
    dirty_groups: HashSet<SizeGroupId>,
    max_dims: HashMap<SizeGroupId, Vec2>,
}

type ChangedMemberQuery<'w, 's> = Query<
    'w,
    's,
    &'static SizeGroupMember,
    Or<(
        Added<SizeGroupMember>,
        Changed<SizeGroupMember>,
        Changed<Children>,
        Changed<ComputedNode>,
        Changed<TextLayoutInfo>,
    )>,
>;

type ChangedChildQuery<'w, 's> =
    Query<'w, 's, &'static ChildOf, Or<(Changed<ComputedNode>, Changed<TextLayoutInfo>)>>;

type MemberNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static SizeGroupMember,
        &'static mut Node,
        Option<&'static ComputedNode>,
        Option<&'static TextLayoutInfo>,
        Option<&'static Children>,
    ),
>;

type ChildMeasureQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Node,
        Option<&'static ComputedNode>,
        Option<&'static TextLayoutInfo>,
    ),
    Without<SizeGroupMember>,
>;

#[inline]
fn resolve_px_gap(val: Val) -> f32 {
    match val {
        Val::Px(v) if v.is_finite() => v.max(0.0),
        Val::Rem(r) if r.is_finite() => (r * 16.0).max(0.0),
        _ => 0.0,
    }
}

#[inline]
fn safe_inv_scale(computed: Option<&ComputedNode>) -> f32 {
    computed.map_or(1.0, |c| {
        let inv = c.inverse_scale_factor();
        if inv.is_finite() && inv > f32::EPSILON {
            inv
        } else {
            1.0
        }
    })
}

fn measure_member_intrinsic_logical_size(
    node: &Node,
    computed: Option<&ComputedNode>,
    self_text: Option<&TextLayoutInfo>,
    children_opt: Option<&Children>,
    child_measures: &ChildMeasureQuery<'_, '_>,
) -> Vec2 {
    let inv = safe_inv_scale(computed);
    let chrome_phys = computed.map_or(Vec2::ZERO, |c| {
        c.padding.min_inset + c.padding.max_inset + c.border.min_inset + c.border.max_inset
    });

    if let Some(children) = children_opt
        && !children.is_empty()
    {
        let is_row = matches!(
            node.flex_direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let mut content_phys = Vec2::ZERO;
        let mut flow_count = 0_u16;

        for child in children.iter() {
            let Ok((c_node, c_comp, c_text)) = child_measures.get(child) else {
                continue;
            };
            if c_node.display == Display::None || c_node.position_type == PositionType::Absolute {
                continue;
            }
            let c_sz = c_text
                .filter(|t| t.size.x > 0.0 || t.size.y > 0.0)
                .map(|t| t.size)
                .or_else(|| c_comp.map(ComputedNode::size))
                .unwrap_or(Vec2::ZERO);
            if is_row {
                content_phys.x += c_sz.x;
                content_phys.y = content_phys.y.max(c_sz.y);
            } else {
                content_phys.x = content_phys.x.max(c_sz.x);
                content_phys.y += c_sz.y;
            }
            flow_count = flow_count.saturating_add(1);
        }

        if flow_count > 0 {
            let gaps = f32::from(flow_count - 1);
            let gap_x_logical = if is_row {
                resolve_px_gap(node.column_gap) * gaps
            } else {
                0.0
            };
            let gap_y_logical = if is_row {
                0.0
            } else {
                resolve_px_gap(node.row_gap) * gaps
            };
            let total_logical =
                (content_phys + chrome_phys) * inv + Vec2::new(gap_x_logical, gap_y_logical);
            return Vec2::new(total_logical.x.ceil(), total_logical.y.ceil());
        }
    }

    if let Some(t) = self_text
        && (t.size.x > 0.0 || t.size.y > 0.0)
    {
        let total = (t.size + chrome_phys) * inv;
        return Vec2::new(total.x.ceil(), total.y.ceil());
    }

    computed.map_or(Vec2::ZERO, |c| {
        let logical = c.size() * inv;
        Vec2::new(logical.x.ceil(), logical.y.ceil())
    })
}

/// Synchronizes `Node.min_width` / `Node.min_height` for dirty [`SizeGroupMember`] groups using
/// intrinsic child measurements so members grow and shrink reactively with zero idle churn.
pub fn sync_size_groups(
    changed_members: ChangedMemberQuery<'_, '_>,
    changed_children: ChangedChildQuery<'_, '_>,
    mut removed_members: RemovedComponents<'_, '_, SizeGroupMember>,
    member_lookup: Query<'_, '_, &SizeGroupMember>,
    mut members: MemberNodeQuery<'_, '_>,
    child_measures: ChildMeasureQuery<'_, '_>,
    mut scratch: Local<'_, SizeGroupScratch>,
) {
    let had_removal = removed_members.read().next().is_some();
    if !had_removal && changed_members.is_empty() && changed_children.is_empty() {
        return;
    }

    let SizeGroupScratch {
        dirty_groups,
        max_dims,
    } = &mut *scratch;
    dirty_groups.clear();
    max_dims.clear();

    if had_removal {
        for member in &member_lookup {
            dirty_groups.insert(member.group);
        }
    } else {
        for member in &changed_members {
            dirty_groups.insert(member.group);
        }
        for parent in &changed_children {
            if let Ok(member) = member_lookup.get(parent.0) {
                dirty_groups.insert(member.group);
            }
        }
    }

    if dirty_groups.is_empty() {
        return;
    }

    // Pass 1: compute max intrinsic logical (width, height) per dirty group.
    for (member, node, computed, text_info, children_opt) in &members {
        if !dirty_groups.contains(&member.group) || node.display == Display::None {
            continue;
        }
        let intrinsic = measure_member_intrinsic_logical_size(
            node,
            computed,
            text_info,
            children_opt,
            &child_measures,
        );
        if intrinsic.x <= 0.0 && intrinsic.y <= 0.0 {
            continue;
        }
        let entry = max_dims.entry(member.group).or_insert(Vec2::ZERO);
        entry.x = entry.x.max(intrinsic.x);
        entry.y = entry.y.max(intrinsic.y);
    }

    // Pass 2: apply exact `min_width` / `min_height` only when delta exceeds `SIZE_GROUP_EPSILON_PX`.
    for (member, mut node, _, _, _) in &mut members {
        let Some(&max_sz) = max_dims.get(&member.group) else {
            continue;
        };
        if member.axis.syncs_width() && max_sz.x > 0.0 {
            let needs_w = match node.as_ref().min_width {
                Val::Px(cur) => (cur - max_sz.x).abs() > SIZE_GROUP_EPSILON_PX,
                _ => true,
            };
            if needs_w {
                node.min_width = Val::Px(max_sz.x);
            }
        }
        if member.axis.syncs_height() && max_sz.y > 0.0 {
            let needs_h = match node.as_ref().min_height {
                Val::Px(cur) => (cur - max_sz.y).abs() > SIZE_GROUP_EPSILON_PX,
                _ => true,
            };
            if needs_h {
                node.min_height = Val::Px(max_sz.y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn_pill(
        world: &mut World,
        group: SizeGroupId,
        axis: SizeGroupAxis,
        child_phys_size: Vec2,
        scale_factor: f32,
    ) -> (Entity, Entity) {
        let inv = 1.0 / scale_factor;
        let pad_phys = 10.0 * scale_factor;
        let border_phys = 1.0 * scale_factor;
        let mut child_ent = Entity::PLACEHOLDER;
        let parent_ent = world
            .spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                    ..default()
                },
                ComputedNode {
                    inverse_scale_factor: inv,
                    padding: BorderRect::axes(pad_phys, 4.0 * scale_factor),
                    border: BorderRect::all(border_phys),
                    size: child_phys_size + Vec2::new(pad_phys * 2.0 + border_phys * 2.0, 0.0),
                    ..default()
                },
                SizeGroupMember { group, axis },
            ))
            .with_children(|p| {
                child_ent = p
                    .spawn((
                        Node::default(),
                        ComputedNode {
                            inverse_scale_factor: inv,
                            size: child_phys_size,
                            ..default()
                        },
                    ))
                    .id();
            })
            .id();
        (parent_ent, child_ent)
    }

    #[test]
    fn size_group_grows_shrinks_handles_hidpi_and_has_zero_idle_churn() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, VutSizeGroupPlugin));

        let group = SizeGroupId::new();
        // 2x HiDPI: child A = 80 phys px (40 logical) + 22 logical chrome = 62 logical px.
        // child B = 20 phys px (10 logical) + 22 logical chrome = 32 logical px.
        let (pill_a, child_a) = spawn_pill(
            app.world_mut(),
            group,
            SizeGroupAxis::Width,
            Vec2::new(80.0, 28.0),
            2.0,
        );
        let (pill_b, _) = spawn_pill(
            app.world_mut(),
            group,
            SizeGroupAxis::Width,
            Vec2::new(20.0, 28.0),
            2.0,
        );
        app.update();

        assert_eq!(
            app.world().get::<Node>(pill_a).map(|n| n.min_width),
            Some(Val::Px(62.0))
        );
        assert_eq!(
            app.world().get::<Node>(pill_b).map(|n| n.min_width),
            Some(Val::Px(62.0))
        );

        // Idle frame must produce zero Node change ticks.
        app.update();
        let tick_before = app.world().read_change_tick();
        app.update();
        let b_changed = app
            .world()
            .entity(pill_b)
            .get_ref::<Node>()
            .is_some_and(|n| {
                n.last_changed()
                    .is_newer_than(tick_before, app.world().read_change_tick())
            });
        assert!(
            !b_changed,
            "Settled SizeGroup must produce zero idle Node mutations"
        );

        // Reactive shrink: rebind A from "Space" (40 logical) to "Q" (12 logical) -> 34 logical total.
        if let Some(mut c) = app.world_mut().get_mut::<ComputedNode>(child_a) {
            c.size = Vec2::new(24.0, 28.0);
        }
        app.update();
        assert_eq!(
            app.world().get::<Node>(pill_a).map(|n| n.min_width),
            Some(Val::Px(34.0))
        );
        assert_eq!(
            app.world().get::<Node>(pill_b).map(|n| n.min_width),
            Some(Val::Px(34.0))
        );

        // Despawn A -> B shrinks cleanly to its own 32 logical px.
        app.world_mut().entity_mut(pill_a).despawn();
        app.update();
        assert_eq!(
            app.world().get::<Node>(pill_b).map(|n| n.min_width),
            Some(Val::Px(32.0))
        );
    }
}
