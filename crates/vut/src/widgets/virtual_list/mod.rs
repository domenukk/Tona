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
    widget::Widget,
};

const MAX_SCROLL_ANCESTOR_HOPS: u8 = 4;

/// Component storing the currently bound logical item index of a pooled virtualized row.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct VirtualItem {
    /// Logical index of the item currently bound to this pooled entity.
    pub index: usize,
}

/// Maintains virtualized item dimensions, column count, and total logical item count.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct VirtualListState {
    /// Total number of logical items in the list.
    pub count: usize,
    /// Width of each item in logical pixels.
    pub item_width: f32,
    /// Height of each item in logical pixels.
    pub item_height: f32,
    /// Number of columns in the grid (`>= 1`).
    pub columns: usize,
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
    /// Number of columns (`1` for a list).
    pub columns: usize,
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
            builder,
        }
    }

    /// Sets the logical size of each item.
    #[must_use]
    pub const fn item_size(mut self, width: f32, height: f32) -> Self {
        self.item_size = Vec2::new(width, height);
        self
    }

    /// Sets the number of columns.
    #[must_use]
    pub const fn columns(mut self, cols: usize) -> Self {
        self.columns = cols;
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
        let cols = self.columns.max(1);
        let rows = self.count.div_ceil(cols);

        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Px(grid_index_to_f32(rows) * self.item_size.y),
                ..default()
            },
            VirtualListState {
                count: self.count,
                item_width: self.item_size.x,
                item_height: self.item_size.y,
                columns: cols,
            },
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::List)
                .label("Virtual List"),
        ));
        self.modifier.apply(&mut cmd);

        let id = cmd.id();

        cmd.with_children(|child_builder| {
            let pool_size = self.count.min(100);
            for i in 0..pool_size {
                let item = (self.builder)(i, child_builder, env);
                let row = i.div_euclid(cols);
                let col = i % cols;
                child_builder.commands().entity(item).insert((
                    VirtualItem { index: i },
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Px(self.item_size.x),
                        height: Val::Px(self.item_size.y),
                        top: Val::Px(grid_index_to_f32(row) * self.item_size.y),
                        left: Val::Px(grid_index_to_f32(col) * self.item_size.x),
                        ..default()
                    },
                ));
            }
        });

        id
    }
}

fn find_scroll_state(
    entity: Entity,
    parents: &Query<'_, '_, &ChildOf>,
    scroll_states: &Query<'_, '_, Ref<'_, ScrollState>>,
) -> Option<(f32, bool)> {
    let mut cur = Some(entity);
    let mut hops = 0_u8;
    while let Some(e) = cur {
        if let Ok(scroll) = scroll_states.get(e) {
            return Some((scroll.offset_y, scroll.is_changed()));
        }
        hops = hops.saturating_add(1);
        if hops > MAX_SCROLL_ANCESTOR_HOPS {
            break;
        }
        cur = parents.get(e).map_or(None, |p| Some(p.0));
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

/// System recycling pooled [`VirtualItem`] entities from enclosing [`ScrollState`],
/// [`UiGlobalTransform`] + [`ComputedNode`] (`VutGamePlugin` safe), or legacy [`GlobalTransform`].
pub fn update_virtual_list_recycler(
    list_query: VirtualListRecyclerQuery<'_, '_>,
    parents: Query<'_, '_, &ChildOf>,
    scroll_states: Query<'_, '_, Ref<'_, ScrollState>>,
    mut item_query: Query<'_, '_, (&mut VirtualItem, &mut Node)>,
    mut commands: Commands<'_, '_>,
) {
    for (entity, state, ui_gt_opt, computed_opt, gt_opt, children) in list_query.iter() {
        let scroll_res = find_scroll_state(entity, &parents, &scroll_states);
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

        let item_height = state.item_height;
        let item_width = if state.item_width.is_finite() {
            state.item_width
        } else {
            0.0
        };
        if !item_height.is_finite() || item_height <= 0.0 {
            continue;
        }

        let scroll_y = if let Some((sy, _)) = scroll_res {
            if sy.is_finite() && sy > 0.0 { sy } else { 0.0 }
        } else if let Some(gt) = gt_opt
            && *gt != GlobalTransform::IDENTITY
        {
            let vy = gt.translation().y;
            if vy.is_finite() && vy < 0.0 { -vy } else { 0.0 }
        } else if let Some(ui_gt) = ui_gt_opt {
            let inv_scale = computed_opt.map_or(1.0, |c| {
                let inv = c.inverse_scale_factor();
                if inv.is_finite() && inv > f32::EPSILON {
                    inv
                } else {
                    1.0
                }
            });
            let half_h = computed_opt.map_or(0.0, |c| c.size().y * inv_scale * 0.5);
            let top_y = ui_gt.translation.y * inv_scale - half_h;
            if top_y.is_finite() && top_y < 0.0 {
                -top_y
            } else {
                0.0
            }
        } else {
            0.0
        };

        let columns = state.columns.max(1);
        let start_row_f32 = (scroll_y / item_height).floor().max(0.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "start_row_f32 is finite, floored, and clamped >= 0.0"
        )]
        let start_row = start_row_f32 as usize;
        let mut start_idx = start_row.saturating_mul(columns);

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
                // Modulo ring-buffer slot mapping: scrolling by K rows recycles strictly K
                // pooled entities (O(K) OnBindItem triggers and Node writes instead of O(pool_size)).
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
                    let row = target_idx.div_euclid(columns);
                    let col = target_idx % columns;

                    let new_top = Val::Px(grid_index_to_f32(row) * item_height);
                    let new_left = Val::Px(grid_index_to_f32(col) * item_width);
                    let node_ref = node.as_ref();
                    if node_ref.top != new_top
                        || node_ref.left != new_left
                        || node_ref.display != Display::Flex
                    {
                        let node_mut = node.as_mut();
                        node_mut.top = new_top;
                        node_mut.left = new_left;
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
