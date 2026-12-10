//! Fixed-pool O(1)-DOM virtualized list & grid recycler ([`VirtualList`](crate::widgets::virtual_list::VirtualList)).
//!
//! Reads live scroll offsets from the enclosing [`ScrollState`](crate::scroll::ScrollState) (or `UiGlobalTransform` +
//! `ComputedNode`, with legacy `GlobalTransform` fallback) so 10,000+ row virtualization runs
//! identically under both [`VutGamePlugin`](crate::VutGamePlugin) (`attach_3d_transforms_to_nodes: false`)
//! and [`VutPlugin`](crate::VutPlugin).

use bevy::prelude::*;

use crate::{
    environment::VutEnvironment,
    scroll::ScrollState,
    style::{HasModifier, Modifier},
    touch::safe_inv_scale,
    widget::Widget,
    widgets::scroll_view::ScrollState as WidgetScrollState,
};

const MAX_SCROLL_ANCESTOR_HOPS: u8 = 4;
const DEFAULT_KEYBOARD_PAGE_ITEMS: usize = 8;

/// Message emitted whenever keyboard navigation moves the active row/cell of a [`VirtualList`].
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualListSelectionChanged {
    /// Entity owning the [`VirtualListState`].
    pub list: Entity,
    /// Newly focused logical item index (`0..count`).
    pub index: usize,
}

/// Primary scroll/layout axis for [`VirtualList`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Reflect)]
pub enum VirtualListAxis {
    /// Classic vertical list or row-major grid (default).
    #[default]
    Vertical,
    /// Horizontal strip or column-major shelf.
    Horizontal,
}

/// Component storing the currently bound logical item index of a pooled virtualized row.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct VirtualItem {
    /// Logical index of the item currently bound to this pooled entity.
    pub index: usize,
}

/// Maintains virtualized item dimensions, axis, optional variable prefix sums, and item count.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct VirtualListState {
    /// Total number of logical items in the list.
    pub count: usize,
    /// Fixed width of each item in logical pixels (used when `item_extents` is empty or vertical).
    pub item_width: f32,
    /// Fixed height of each item in logical pixels (used when `item_extents` is empty or horizontal).
    pub item_height: f32,
    /// Number of cross-axis lanes (`columns` for vertical, `rows` for horizontal; `>= 1`).
    pub columns: usize,
    /// Primary scroll/recycling axis.
    pub axis: VirtualListAxis,
    /// Optional per-item primary-axis extents for variable-size `1`-lane lists.
    item_extents: Vec<f32>,
    /// Cumulative prefix-sum offsets (`len == item_extents.len() + 1` when variable mode is active).
    prefix_offsets: Vec<f32>,
    /// Currently keyboard-focused logical item index, if any.
    focused_index: Option<usize>,
    /// Pending `scroll_to_index` request applied to the enclosing `ScrollState` on the next tick.
    pending_scroll_index: Option<usize>,
}

fn build_prefix_offsets(extents: &[f32]) -> Vec<f32> {
    let mut prefix = Vec::with_capacity(extents.len() + 1);
    let mut acc = 0.0_f32;
    prefix.push(0.0);
    for &raw in extents {
        let ext = if raw.is_finite() && raw > 0.0 {
            raw
        } else {
            0.0
        };
        acc += ext;
        prefix.push(acc);
    }
    prefix
}

impl VirtualListState {
    /// Replaces variable per-item primary-axis extents (`1`-lane vertical or horizontal list),
    /// rebuilding the `O(log N)` prefix-sum table and updating [`Self::count`].
    pub fn set_item_extents(&mut self, extents: Vec<f32>) {
        self.count = extents.len();
        self.prefix_offsets = build_prefix_offsets(&extents);
        self.item_extents = extents;
    }

    /// Updates total logical [`Self::count`] for fixed-extent lists (clearing variable extents if shrunk).
    pub fn set_count(&mut self, count: usize) {
        self.count = count;
        if !self.item_extents.is_empty() && self.item_extents.len() != count {
            self.item_extents.clear();
            self.prefix_offsets.clear();
        }
        if let Some(idx) = self.focused_index {
            self.focused_index = (count > 0).then(|| idx.min(count - 1));
        }
        if let Some(idx) = self.pending_scroll_index {
            self.pending_scroll_index = (count > 0).then(|| idx.min(count - 1));
        }
    }

    /// Returns the currently keyboard-focused logical item index, if any.
    #[inline]
    #[must_use]
    pub const fn focused_index(&self) -> Option<usize> {
        self.focused_index
    }

    /// Computes the primary-axis scroll offset (in logical pixels, `>= 0.0`) aligning `index`'s
    /// leading edge with the viewport start. Returns `0.0` when `self.count == 0`.
    #[must_use]
    pub fn scroll_offset_for_index(&self, index: usize) -> f32 {
        if self.count == 0 {
            return 0.0;
        }
        let clamped = index.min(self.count - 1);
        if let Some((off, _)) = self.item_offset_and_extent(clamped) {
            return off.max(0.0);
        }
        let lanes = self.columns.max(1);
        let major = clamped.div_euclid(lanes);
        let stride = match self.axis {
            VirtualListAxis::Vertical => self.item_height,
            VirtualListAxis::Horizontal => self.item_width,
        };
        let safe_stride = if stride.is_finite() && stride > 0.0 {
            stride
        } else {
            0.0
        };
        grid_index_to_f32(major) * safe_stride
    }

    /// Requests scrolling the enclosing `ScrollState` or `scroll_view::ScrollState` so `index` is
    /// aligned with the leading edge of the viewport on the next recycler pass (stopping inertia).
    pub const fn scroll_to_index(&mut self, index: usize) {
        if self.count == 0 {
            self.pending_scroll_index = None;
        } else {
            let clamped = if index < self.count {
                index
            } else {
                self.count - 1
            };
            self.pending_scroll_index = Some(clamped);
        }
    }

    /// Sets the keyboard-focused logical item index and schedules scrolling it into view.
    pub const fn focus_index(&mut self, index: usize) {
        if self.count == 0 {
            self.focused_index = None;
            self.pending_scroll_index = None;
        } else {
            let clamped = if index < self.count {
                index
            } else {
                self.count - 1
            };
            self.focused_index = Some(clamped);
            self.pending_scroll_index = Some(clamped);
        }
    }

    /// Returns `true` when `O(log N)` variable-extent prefix sums are active.
    #[inline]
    #[must_use]
    pub const fn has_variable_extents(&self) -> bool {
        !self.item_extents.is_empty() && self.prefix_offsets.len() == self.item_extents.len() + 1
    }

    /// Returns total primary-axis scrollable extent in logical pixels.
    #[must_use]
    pub fn total_content_extent(&self) -> f32 {
        if self.has_variable_extents() {
            self.prefix_offsets.last().copied().unwrap_or(0.0)
        } else {
            let lanes = self.columns.max(1);
            let major = self.count.div_ceil(lanes);
            let stride = match self.axis {
                VirtualListAxis::Vertical => self.item_height,
                VirtualListAxis::Horizontal => self.item_width,
            };
            grid_index_to_f32(major) * stride.max(0.0)
        }
    }

    /// Resolves `(offset_px, extent_px)` for logical `index` in variable-extent mode.
    #[must_use]
    pub fn item_offset_and_extent(&self, index: usize) -> Option<(f32, f32)> {
        if !self.has_variable_extents() || index >= self.item_extents.len() {
            return None;
        }
        let off = self.prefix_offsets[index];
        let ext = self.prefix_offsets[index + 1] - off;
        Some((off, ext))
    }

    /// Binary-searches the first logical index overlapping `scroll_px` in `O(log N)` time.
    #[must_use]
    pub fn first_index_at_scroll(&self, scroll_px: f32) -> usize {
        if !self.has_variable_extents()
            || self.count == 0
            || !scroll_px.is_finite()
            || scroll_px <= 0.0
        {
            return 0;
        }
        self.prefix_offsets
            .partition_point(|&off| off <= scroll_px)
            .saturating_sub(1)
            .min(self.count - 1)
    }
}

/// Event triggered on a pooled item entity whenever it is recycled to a new logical `index`.
#[derive(bevy::prelude::EntityEvent, Debug, Clone)]
pub struct OnBindItem {
    /// Pooled item entity.
    #[event_target]
    pub target: Entity,
    /// Newly bound logical index.
    pub index: usize,
}

/// Virtualized list/grid widget rendering `count` items using a bounded fixed entity pool.
///
/// Supports fixed-extent vertical/horizontal lists & grids as well as `O(log N)` variable-extent
/// lists via [`Self::variable_extents`].
pub struct VirtualList<F>
where
    F: Fn(usize, &mut ChildSpawnerCommands<'_>, &VutEnvironment) -> Entity + Send + Sync + 'static,
{
    /// Modifier applied to the list container.
    pub modifier: Modifier,
    /// Total number of logical items.
    pub count: usize,
    /// Logical size of each item.
    pub item_size: Vec2,
    /// Number of cross-axis lanes (`1` for a list).
    pub columns: usize,
    /// Primary scroll/recycling axis.
    pub axis: VirtualListAxis,
    /// Optional per-item primary-axis extents (variable row heights or column widths).
    pub variable_extents: Vec<f32>,
    /// Closure building a pooled item entity for an initial index.
    pub builder: F,
}

impl<F> core::fmt::Debug for VirtualList<F>
where
    F: Fn(usize, &mut ChildSpawnerCommands<'_>, &VutEnvironment) -> Entity + Send + Sync + 'static,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VirtualList")
            .field("count", &self.count)
            .field("item_size", &self.item_size)
            .field("columns", &self.columns)
            .field("axis", &self.axis)
            .field("variable_len", &self.variable_extents.len())
            .finish_non_exhaustive()
    }
}

impl<F> VirtualList<F>
where
    F: Fn(usize, &mut ChildSpawnerCommands<'_>, &VutEnvironment) -> Entity + Send + Sync + 'static,
{
    /// Creates a new `VirtualList` with the given `count` and pooled item `builder`.
    pub const fn new(count: usize, builder: F) -> Self {
        Self {
            modifier: Modifier::new(),
            count,
            item_size: Vec2::new(100.0, 50.0),
            columns: 1,
            axis: VirtualListAxis::Vertical,
            variable_extents: Vec::new(),
            builder,
        }
    }

    /// Sets the logical size of each item.
    #[must_use]
    pub const fn item_size(mut self, width: f32, height: f32) -> Self {
        self.item_size = Vec2::new(width, height);
        self
    }

    /// Sets the number of columns (vertical mode) or rows (horizontal mode).
    #[must_use]
    pub const fn columns(mut self, cols: usize) -> Self {
        self.columns = cols;
        self
    }

    /// Switches recycling and layout to horizontal scrolling (`VirtualListAxis::Horizontal`).
    #[must_use]
    pub const fn horizontal(mut self) -> Self {
        self.axis = VirtualListAxis::Horizontal;
        self
    }

    /// Configures explicit [`VirtualListAxis`] orientation.
    #[must_use]
    pub const fn axis(mut self, axis: VirtualListAxis) -> Self {
        self.axis = axis;
        self
    }

    /// Enables `O(log N)` prefix-sum recycling for variable row heights (or column widths).
    #[must_use]
    pub fn variable_extents(mut self, extents: Vec<f32>) -> Self {
        self.count = extents.len();
        self.variable_extents = extents;
        self
    }
}

impl<F> HasModifier for VirtualList<F>
where
    F: Fn(usize, &mut ChildSpawnerCommands<'_>, &VutEnvironment) -> Entity + Send + Sync + 'static,
{
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[inline]
fn grid_index_to_f32(index: usize) -> f32 {
    let [b0, b1, b2, b3, ..] = index.to_le_bytes();
    let lo = f32::from(u16::from_le_bytes([b0, b1]));
    let hi = f32::from(u16::from_le_bytes([b2, b3]));
    lo + hi * 65_536.0
}

impl<F> Widget for VirtualList<F>
where
    F: Fn(usize, &mut ChildSpawnerCommands<'_>, &VutEnvironment) -> Entity + Send + Sync + 'static,
{
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let is_variable = !self.variable_extents.is_empty();
        let cols = if is_variable { 1 } else { self.columns.max(1) };
        let prefix_offsets = if is_variable {
            build_prefix_offsets(&self.variable_extents)
        } else {
            Vec::new()
        };
        let state = VirtualListState {
            count: self.count,
            item_width: self.item_size.x,
            item_height: self.item_size.y,
            columns: cols,
            axis: self.axis,
            item_extents: self.variable_extents,
            prefix_offsets,
            focused_index: None,
            pending_scroll_index: None,
        };
        let total_extent = state.total_content_extent();
        let (root_w, root_h) = match self.axis {
            VirtualListAxis::Vertical => (Val::Percent(100.0), Val::Px(total_extent)),
            VirtualListAxis::Horizontal => (Val::Px(total_extent), Val::Percent(100.0)),
        };

        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Absolute,
                width: root_w,
                height: root_h,
                ..default()
            },
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::List)
                .label("Virtual List"),
            crate::focus::next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);

        let id = cmd.id();

        cmd.with_children(|child_builder| {
            let pool_size = self.count.min(100);
            for i in 0..pool_size {
                let item = (self.builder)(i, child_builder, env);
                let (left, top, width, height) = compute_slot_rect(&state, i);
                child_builder.commands().entity(item).insert((
                    VirtualItem { index: i },
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Px(width),
                        height: Val::Px(height),
                        top: Val::Px(top),
                        left: Val::Px(left),
                        ..default()
                    },
                ));
            }
        });
        cmd.insert(state);

        id
    }
}

#[inline]
fn compute_slot_rect(state: &VirtualListState, index: usize) -> (f32, f32, f32, f32) {
    let w = if state.item_width.is_finite() {
        state.item_width.max(0.0)
    } else {
        0.0
    };
    let h = if state.item_height.is_finite() {
        state.item_height.max(0.0)
    } else {
        0.0
    };
    if let Some((off, ext)) = state.item_offset_and_extent(index) {
        return match state.axis {
            VirtualListAxis::Vertical => (0.0, off, w, ext),
            VirtualListAxis::Horizontal => (off, 0.0, ext, h),
        };
    }
    let lanes = state.columns.max(1);
    let major = index.div_euclid(lanes);
    let minor = index % lanes;
    match state.axis {
        VirtualListAxis::Vertical => (
            grid_index_to_f32(minor) * w,
            grid_index_to_f32(major) * h,
            w,
            h,
        ),
        VirtualListAxis::Horizontal => (
            grid_index_to_f32(major) * w,
            grid_index_to_f32(minor) * h,
            w,
            h,
        ),
    }
}

/// Unified lookup across both [`ScrollState`] and
/// [`WidgetScrollState`] ancestors.
#[derive(bevy::ecs::system::SystemParam)]
pub struct VirtualListScrollLookup<'w, 's> {
    parents: Query<'w, 's, &'static ChildOf>,
    unified: Query<'w, 's, Ref<'static, ScrollState>>,
    legacy: Query<'w, 's, Ref<'static, WidgetScrollState>>,
}

impl core::fmt::Debug for VirtualListScrollLookup<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VirtualListScrollLookup")
            .finish_non_exhaustive()
    }
}

fn resolve_scroll_ancestor(
    entity: Entity,
    parents: &Query<'_, '_, &ChildOf>,
    unified: &Query<'_, '_, &mut ScrollState>,
    legacy: &Query<'_, '_, &mut WidgetScrollState>,
) -> Option<(Entity, bool)> {
    let mut cur = Some(entity);
    let mut hops = 0_u8;
    while let Some(e) = cur {
        if unified.contains(e) {
            return Some((e, false));
        }
        if legacy.contains(e) {
            return Some((e, true));
        }
        hops = hops.saturating_add(1);
        if hops > MAX_SCROLL_ANCESTOR_HOPS {
            break;
        }
        cur = match parents.get(e) {
            Ok(p) => Some(p.0),
            Err(err) => {
                tracing::trace!(
                    ?e,
                    "VirtualList reached root while resolving scroll ancestor: {err}"
                );
                None
            }
        };
    }
    None
}

fn apply_scroll_offset_to_ancestor(
    target_px: f32,
    axis: VirtualListAxis,
    ancestor: Entity,
    is_legacy: bool,
    unified: &mut Query<'_, '_, &mut ScrollState>,
    legacy: &mut Query<'_, '_, &mut WidgetScrollState>,
) {
    let safe_px = if target_px.is_finite() {
        target_px.max(0.0)
    } else {
        0.0
    };
    if is_legacy {
        if let Ok(mut scroll) = legacy.get_mut(ancestor) {
            let max_depth = scroll.as_ref().max_depth;
            let s = scroll.as_mut();
            match axis {
                VirtualListAxis::Vertical => {
                    let clamped = if max_depth.y > 0.0 {
                        safe_px.min(max_depth.y)
                    } else {
                        safe_px
                    };
                    s.offset.y = -clamped;
                    s.prev_offset.y = -clamped;
                    s.velocity.y = 0.0;
                }
                VirtualListAxis::Horizontal => {
                    let clamped = if max_depth.x > 0.0 {
                        safe_px.min(max_depth.x)
                    } else {
                        safe_px
                    };
                    s.offset.x = -clamped;
                    s.prev_offset.x = -clamped;
                    s.velocity.x = 0.0;
                }
            }
        }
    } else if let Ok(mut scroll) = unified.get_mut(ancestor) {
        let s = scroll.as_mut();
        match axis {
            VirtualListAxis::Vertical => {
                s.offset_y = safe_px;
                s.velocity_y = 0.0;
            }
            VirtualListAxis::Horizontal => {
                s.offset_x = safe_px;
                s.velocity_x = 0.0;
            }
        }
    }
}

fn legacy_scroll_distance(raw: f32, max_depth_axis: f32) -> f32 {
    if !raw.is_finite() {
        return 0.0;
    }
    if max_depth_axis > 0.0 || raw < 0.0 {
        (-raw).max(0.0)
    } else {
        raw.max(0.0)
    }
}

fn find_scroll_state(
    entity: Entity,
    lookup: &VirtualListScrollLookup<'_, '_>,
) -> Option<(Vec2, bool)> {
    let mut cur = Some(entity);
    let mut hops = 0_u8;
    while let Some(e) = cur {
        if let Ok(scroll) = lookup.unified.get(e) {
            return Some((
                Vec2::new(scroll.offset_x, scroll.offset_y),
                scroll.is_changed(),
            ));
        }
        if let Ok(scroll) = lookup.legacy.get(e) {
            let max_d = scroll.max_depth;
            return Some((
                Vec2::new(
                    legacy_scroll_distance(scroll.offset.x, max_d.x),
                    legacy_scroll_distance(scroll.offset.y, max_d.y),
                ),
                scroll.is_changed(),
            ));
        }
        hops = hops.saturating_add(1);
        if hops > MAX_SCROLL_ANCESTOR_HOPS {
            break;
        }
        cur = match lookup.parents.get(e) {
            Ok(p) => Some(p.0),
            Err(err) => {
                tracing::trace!(
                    ?e,
                    "VirtualList reached root ancestor while resolving scroll: {err}"
                );
                None
            }
        };
    }
    None
}

type VirtualListRecyclerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Ref<'static, VirtualListState>,
        Option<Ref<'static, UiGlobalTransform>>,
        Option<Ref<'static, ComputedNode>>,
        Option<Ref<'static, GlobalTransform>>,
        Ref<'static, Children>,
    ),
>;

/// Mutable ancestor scroll-state lookup used by [`apply_virtual_list_pending_scroll`] and
/// [`handle_virtual_list_keyboard`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct VirtualListScrollMut<'w, 's> {
    parents: Query<'w, 's, &'static ChildOf>,
    computed: Query<'w, 's, &'static ComputedNode>,
    unified: Query<'w, 's, &'static mut ScrollState>,
    legacy: Query<'w, 's, &'static mut WidgetScrollState>,
}

impl core::fmt::Debug for VirtualListScrollMut<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VirtualListScrollMut")
            .finish_non_exhaustive()
    }
}

/// Applies pending [`VirtualListState::scroll_to_index`] requests directly to the enclosing
/// unified [`ScrollState`] or legacy [`WidgetScrollState`] before recycling runs.
pub fn apply_virtual_list_pending_scroll(
    mut list_query: Query<'_, '_, (Entity, &mut VirtualListState)>,
    mut scroll: VirtualListScrollMut<'_, '_>,
) {
    for (entity, mut state) in &mut list_query {
        let Some(target_idx) = state.as_ref().pending_scroll_index else {
            continue;
        };
        let target_px = state.as_ref().scroll_offset_for_index(target_idx);
        let axis = state.as_ref().axis;
        state.pending_scroll_index = None;
        if let Some((ancestor, is_legacy)) =
            resolve_scroll_ancestor(entity, &scroll.parents, &scroll.unified, &scroll.legacy)
        {
            apply_scroll_offset_to_ancestor(
                target_px,
                axis,
                ancestor,
                is_legacy,
                &mut scroll.unified,
                &mut scroll.legacy,
            );
        }
    }
}

/// Handles keyboard navigation (`ArrowUp`/`Down`/`Left`/`Right`, `PageUp`/`PageDown`, `Home`/`End`)
/// when a [`VirtualList`] (or one of its pooled item entities) holds focus.
pub fn handle_virtual_list_keyboard(
    keyboard: Option<Res<'_, ButtonInput<KeyCode>>>,
    focus_manager: Option<ResMut<'_, crate::focus::FocusManager>>,
    mut list_query: Query<'_, '_, (Entity, &mut VirtualListState)>,
    mut scroll: VirtualListScrollMut<'_, '_>,
    mut out: MessageWriter<'_, VirtualListSelectionChanged>,
) {
    let (Some(kb), Some(mut fm)) = (keyboard, focus_manager) else {
        return;
    };
    let Some(focused) = fm.as_ref().focused_entity else {
        return;
    };
    let list_entity = if list_query.contains(focused) {
        Some(focused)
    } else {
        match scroll.parents.get(focused) {
            Ok(p) if list_query.contains(p.0) => Some(p.0),
            Ok(_) => None,
            Err(err) => {
                tracing::trace!(?focused, "Focused entity has no parent VirtualList: {err}");
                None
            }
        }
    };
    let Some(entity) = list_entity else {
        return;
    };
    let Ok((_, mut state)) = list_query.get_mut(entity) else {
        return;
    };
    let count = state.as_ref().count;
    if count == 0 {
        return;
    }
    let axis = state.as_ref().axis;
    let lanes = if state.as_ref().has_variable_extents() {
        1
    } else {
        state.as_ref().columns.max(1)
    };
    let ancestor_opt =
        resolve_scroll_ancestor(entity, &scroll.parents, &scroll.unified, &scroll.legacy);
    let viewport_span = match ancestor_opt {
        Some((anc, _)) => match scroll.computed.get(anc) {
            Ok(c) => {
                let sz = c.size() * safe_inv_scale(c);
                match axis {
                    VirtualListAxis::Vertical => sz.y,
                    VirtualListAxis::Horizontal => sz.x,
                }
            }
            Err(err) => {
                tracing::trace!(
                    ?anc,
                    "VirtualList scroll ancestor lacks ComputedNode: {err}"
                );
                0.0
            }
        },
        None => 0.0,
    };
    let stride = match axis {
        VirtualListAxis::Vertical => state.as_ref().item_height,
        VirtualListAxis::Horizontal => state.as_ref().item_width,
    };
    let page_major = if viewport_span > 0.0 && stride.is_finite() && stride > 0.0 {
        ((viewport_span / stride).floor() as usize).max(1)
    } else {
        DEFAULT_KEYBOARD_PAGE_ITEMS
    };
    let page_step = page_major.saturating_mul(lanes).max(1);

    let (next_key, prev_key, cross_next, cross_prev) = match axis {
        VirtualListAxis::Vertical => (
            KeyCode::ArrowDown,
            KeyCode::ArrowUp,
            KeyCode::ArrowRight,
            KeyCode::ArrowLeft,
        ),
        VirtualListAxis::Horizontal => (
            KeyCode::ArrowRight,
            KeyCode::ArrowLeft,
            KeyCode::ArrowDown,
            KeyCode::ArrowUp,
        ),
    };

    let cur = state.as_ref().focused_index;
    let next_idx = if kb.just_pressed(KeyCode::Home) {
        Some(0)
    } else if kb.just_pressed(KeyCode::End) {
        Some(count - 1)
    } else if kb.just_pressed(KeyCode::PageDown) {
        Some(cur.map_or(0, |i| i.saturating_add(page_step).min(count - 1)))
    } else if kb.just_pressed(KeyCode::PageUp) {
        Some(cur.map_or(0, |i| i.saturating_sub(page_step)))
    } else if kb.just_pressed(next_key) {
        Some(cur.map_or(0, |i| i.saturating_add(lanes).min(count - 1)))
    } else if kb.just_pressed(prev_key) {
        Some(cur.map_or(0, |i| i.saturating_sub(lanes)))
    } else if lanes > 1 && kb.just_pressed(cross_next) {
        Some(cur.map_or(0, |i| i.saturating_add(1).min(count - 1)))
    } else if lanes > 1 && kb.just_pressed(cross_prev) {
        Some(cur.map_or(0, |i| i.saturating_sub(1)))
    } else {
        None
    };

    let Some(target_idx) = next_idx else {
        return;
    };
    crate::focus::reveal_focus_visible(&mut fm);
    state.focused_index = Some(target_idx);
    let item_start = state.as_ref().scroll_offset_for_index(target_idx);
    let item_extent = state
        .as_ref()
        .item_offset_and_extent(target_idx)
        .map_or_else(|| stride.max(0.0), |(_, ext)| ext);
    if let Some((ancestor, is_legacy)) = ancestor_opt {
        let cur_scroll = if is_legacy {
            match scroll.legacy.get(ancestor) {
                Ok(s) => match axis {
                    VirtualListAxis::Vertical => legacy_scroll_distance(s.offset.y, s.max_depth.y),
                    VirtualListAxis::Horizontal => {
                        legacy_scroll_distance(s.offset.x, s.max_depth.x)
                    }
                },
                Err(err) => {
                    tracing::trace!(?ancestor, "Legacy ScrollState unavailable: {err}");
                    0.0
                }
            }
        } else {
            match scroll.unified.get(ancestor) {
                Ok(s) => match axis {
                    VirtualListAxis::Vertical => s.offset_y.max(0.0),
                    VirtualListAxis::Horizontal => s.offset_x.max(0.0),
                },
                Err(err) => {
                    tracing::trace!(?ancestor, "Unified ScrollState unavailable: {err}");
                    0.0
                }
            }
        };
        let desired_scroll = if viewport_span > 0.0 {
            if item_start < cur_scroll {
                Some(item_start)
            } else if item_start + item_extent > cur_scroll + viewport_span {
                Some((item_start + item_extent - viewport_span).max(0.0))
            } else {
                None
            }
        } else {
            Some(item_start)
        };
        if let Some(target_px) = desired_scroll {
            apply_scroll_offset_to_ancestor(
                target_px,
                axis,
                ancestor,
                is_legacy,
                &mut scroll.unified,
                &mut scroll.legacy,
            );
        }
    }
    out.write(VirtualListSelectionChanged {
        list: entity,
        index: target_idx,
    });
}

/// System recycling pooled [`VirtualItem`] entities from enclosing unified or legacy `ScrollState`,
/// [`UiGlobalTransform`] + [`ComputedNode`] (`VutGamePlugin` safe), or legacy [`GlobalTransform`].
pub fn update_virtual_list_recycler(
    list_query: VirtualListRecyclerQuery<'_, '_>,
    scroll_lookup: VirtualListScrollLookup<'_, '_>,
    mut item_query: Query<'_, '_, (&mut VirtualItem, &mut Node)>,
    mut commands: Commands<'_, '_>,
) {
    for (entity, state, ui_gt_opt, computed_opt, gt_opt, children) in list_query.iter() {
        let scroll_res = find_scroll_state(entity, &scroll_lookup);
        let scroll_changed = scroll_res.is_some_and(|(_, changed)| changed);
        let ui_tf_changed = ui_gt_opt.as_ref().is_some_and(DetectChanges::is_changed);
        let gt_changed = gt_opt.as_ref().is_some_and(DetectChanges::is_changed);

        if !state.is_changed()
            && !scroll_changed
            && !ui_tf_changed
            && !gt_changed
            && !children.is_changed()
        {
            continue;
        }

        let is_horizontal = matches!(state.axis, VirtualListAxis::Horizontal);
        let fixed_stride = if is_horizontal {
            state.item_width
        } else {
            state.item_height
        };
        if !state.has_variable_extents() && (!fixed_stride.is_finite() || fixed_stride <= 0.0) {
            continue;
        }

        let scroll_pos = if let Some((offset, _)) = scroll_res {
            let v = if is_horizontal { offset.x } else { offset.y };
            if v.is_finite() && v > 0.0 { v } else { 0.0 }
        } else if let Some(gt) = gt_opt
            && *gt != GlobalTransform::IDENTITY
        {
            let v = if is_horizontal {
                gt.translation().x
            } else {
                gt.translation().y
            };
            if v.is_finite() && v < 0.0 { -v } else { 0.0 }
        } else if let Some(ui_gt) = ui_gt_opt {
            let inv_scale = computed_opt.as_deref().map_or(1.0, safe_inv_scale);
            let half = computed_opt.map_or(0.0, |c| {
                let sz = if is_horizontal {
                    c.size().x
                } else {
                    c.size().y
                };
                sz * inv_scale * 0.5
            });
            let origin = if is_horizontal {
                ui_gt.translation.x * inv_scale - half
            } else {
                ui_gt.translation.y * inv_scale - half
            };
            if origin.is_finite() && origin < 0.0 {
                -origin
            } else {
                0.0
            }
        } else {
            0.0
        };

        let mut start_idx = if state.has_variable_extents() {
            state.first_index_at_scroll(scroll_pos)
        } else {
            let lanes = state.columns.max(1);
            let start_major_f32 = (scroll_pos / fixed_stride).floor().max(0.0);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "start_major_f32 is finite, floored, and clamped >= 0.0"
            )]
            let start_major = start_major_f32 as usize;
            start_major.saturating_mul(lanes)
        };

        let pool_size = children.len();
        if pool_size == 0 {
            continue;
        }

        if start_idx.saturating_add(pool_size) > state.count {
            start_idx = state.count.saturating_sub(pool_size);
        }

        let ring_shift = start_idx % pool_size;
        for (i, child) in children.iter().enumerate() {
            if let Ok((mut v_item, mut node)) = item_query.get_mut(child) {
                let offset = if i >= ring_shift {
                    i - ring_shift
                } else {
                    i + pool_size - ring_shift
                };
                let target_idx = start_idx + offset;

                if target_idx < state.count {
                    let changed = v_item.as_ref().index != target_idx;
                    if changed {
                        v_item.index = target_idx;
                    }
                    let (left_px, top_px, width_px, height_px) =
                        compute_slot_rect(&state, target_idx);
                    let new_top = Val::Px(top_px);
                    let new_left = Val::Px(left_px);
                    let new_w = Val::Px(width_px);
                    let new_h = Val::Px(height_px);
                    let node_ref = node.as_ref();
                    if node_ref.top != new_top
                        || node_ref.left != new_left
                        || node_ref.width != new_w
                        || node_ref.height != new_h
                        || node_ref.display != Display::Flex
                    {
                        let node_mut = node.as_mut();
                        node_mut.top = new_top;
                        node_mut.left = new_left;
                        node_mut.width = new_w;
                        node_mut.height = new_h;
                        node_mut.display = Display::Flex;
                    }

                    if changed {
                        commands.entity(child).trigger(|e| OnBindItem {
                            target: e,
                            index: target_idx,
                        });
                    }
                } else if node.as_ref().display != Display::None {
                    node.display = Display::None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VutGamePlugin;

    #[test]
    fn virtual_list_recycles_ten_thousand_rows_under_vut_game_plugin_without_global_transform() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, VutGamePlugin));

        let env = VutEnvironment::new();
        let scroller = app
            .world_mut()
            .spawn((
                Node::default(),
                ScrollState {
                    offset_y: 0.0,
                    ..default()
                },
            ))
            .id();

        let mut list_ent = Entity::PLACEHOLDER;
        app.world_mut()
            .commands()
            .entity(scroller)
            .with_children(|p| {
                list_ent = VirtualList::new(10_000, |idx, sp, _| {
                    sp.spawn((Node::default(), Text::new(format!("Row {idx}"))))
                        .id()
                })
                .item_size(300.0, 40.0)
                .spawn(p, &env);
            });

        app.update();

        // Confirm VutGamePlugin attaches ZERO GlobalTransform components to VirtualList!
        assert!(
            app.world().get::<GlobalTransform>(list_ent).is_none(),
            "VutGamePlugin must not attach 3D GlobalTransform to UI nodes"
        );
        let pool_len = app
            .world()
            .get::<Children>(list_ent)
            .expect("pooled children")
            .len();
        assert_eq!(pool_len, 100);

        // Scroll down to row 5,000 (scroll_y = 5000 * 40 = 200,000 px) -> recycler must bind row 5000!
        app.world_mut()
            .get_mut::<ScrollState>(scroller)
            .expect("scroll state")
            .offset_y = 200_000.0;
        app.update();

        let first_child = *app
            .world()
            .get::<Children>(list_ent)
            .expect("children")
            .first()
            .expect("first pooled item");
        let bound_index = app
            .world()
            .get::<VirtualItem>(first_child)
            .expect("VirtualItem")
            .index;
        assert_eq!(
            bound_index, 5000,
            "VirtualList must recycle via ScrollState under VutGamePlugin without GlobalTransform"
        );
    }

    #[test]
    fn ring_buffer_scrolling_recycles_only_newly_entered_rows() {
        use core::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let bind_calls = Arc::new(AtomicUsize::new(0));
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, VutGamePlugin));

        let env = VutEnvironment::new();
        let scroller = app
            .world_mut()
            .spawn((
                Node::default(),
                ScrollState {
                    offset_y: 0.0,
                    ..default()
                },
            ))
            .id();

        let mut list_ent = Entity::PLACEHOLDER;
        let counter_for_builder = Arc::clone(&bind_calls);
        app.world_mut()
            .commands()
            .entity(scroller)
            .with_children(|p| {
                list_ent = VirtualList::new(10_000, move |idx, sp, _| {
                    let c = Arc::clone(&counter_for_builder);
                    sp.spawn((Node::default(), Text::new(format!("Row {idx}"))))
                        .observe(move |_: On<'_, '_, OnBindItem>| {
                            c.fetch_add(1, Ordering::Relaxed);
                        })
                        .id()
                })
                .item_size(300.0, 40.0)
                .spawn(p, &env);
            });

        app.update();
        bind_calls.store(0, Ordering::SeqCst);

        // Scroll down by 1 row (+40 px): strictly 1 pooled entity recycles (0 -> 100).
        app.world_mut()
            .get_mut::<ScrollState>(scroller)
            .expect("scroll state")
            .offset_y = 40.0;
        app.update();
        assert_eq!(
            bind_calls.swap(0, Ordering::SeqCst),
            1,
            "Scrolling by 1 row must trigger exactly 1 OnBindItem, not O(pool_size)"
        );

        // Scroll down by 10 more rows (+400 px -> start_idx = 11): strictly 10 entities recycle.
        app.world_mut()
            .get_mut::<ScrollState>(scroller)
            .expect("scroll state")
            .offset_y = 440.0;
        app.update();
        assert_eq!(
            bind_calls.swap(0, Ordering::SeqCst),
            10,
            "Scrolling by 10 rows must trigger exactly 10 OnBindItem events"
        );

        // Verify all 100 visible indices 11..111 are bound with zero duplicates or gaps.
        let children: Vec<Entity> = app
            .world()
            .get::<Children>(list_ent)
            .expect("children")
            .iter()
            .collect();
        let mut indices: Vec<usize> = children
            .iter()
            .map(|&e| app.world().get::<VirtualItem>(e).expect("item").index)
            .collect();
        indices.sort_unstable();
        let expected: Vec<usize> = (11..111).collect();
        assert_eq!(indices, expected);
    }
}
