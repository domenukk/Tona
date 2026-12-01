use alloc::collections::VecDeque;

use bevy::{ecs::hierarchy::ChildOf, prelude::*};

use crate::{
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::{Widget, WidgetTuple},
};

/// Base friction applied to scroll velocity each frame (higher = less friction).
const SCROLL_FRICTION: f32 = 0.92;
/// Spring stiffness for rubber-band overscroll pull-back.
const RUBBER_BAND_STIFFNESS: f32 = 0.08;
/// Extra damping applied in the rubber-band overscroll zone.
const RUBBER_BAND_DAMPING: f32 = 0.75;
/// Maximum rubber-band overscroll in pixels before hard-clamping.
const MAX_OVERSCROLL_PX: f32 = 80.0;
/// Logical pixels scrolled per mouse wheel line step.
const WHEEL_LINE_SCROLL_PX: f32 = 20.0;
/// Velocity magnitude below which momentum settles to zero.
const VELOCITY_EPSILON: f32 = 1e-3;
/// Overscroll distance below which rubber-band settles to the boundary.
const OFFSET_EPSILON: f32 = 1e-3;
/// Velocity scaling factor for smooth fast-flick friction boost.
const VELOCITY_FRICTION_BOOST_FACTOR: f32 = 0.0002;
/// Maximum additive friction boost for fast flicks.
const MAX_VELOCITY_FRICTION_BOOST: f32 = 0.03;

/// Converts a [`ComputedNode`]'s physical pixel size into logical UI pixels.
#[must_use]
fn logical_node_size(computed: &ComputedNode) -> Vec2 {
    let inv = computed.inverse_scale_factor();
    let safe_inv = if inv.is_finite() && inv > f32::EPSILON {
        inv
    } else {
        1.0
    };
    computed.size() * safe_inv
}

/// Steps one scroll axis with momentum and rubber-band boundary pull-back.
const fn step_scroll_axis(offset: &mut f32, velocity: &mut f32, max_scroll: f32) {
    let speed = velocity.abs();
    let friction =
        SCROLL_FRICTION + (speed * VELOCITY_FRICTION_BOOST_FACTOR).min(MAX_VELOCITY_FRICTION_BOOST);

    *offset += *velocity;
    *velocity *= friction;

    if *offset < 0.0 {
        *offset = (*offset).max(-MAX_OVERSCROLL_PX);
        let displacement = *offset;
        *velocity -= displacement * RUBBER_BAND_STIFFNESS;
        *velocity *= RUBBER_BAND_DAMPING;
        if offset.abs() < OFFSET_EPSILON && velocity.abs() < VELOCITY_EPSILON {
            *offset = 0.0;
            *velocity = 0.0;
        }
    } else if *offset > max_scroll {
        *offset = (*offset).min(max_scroll + MAX_OVERSCROLL_PX);
        let displacement = *offset - max_scroll;
        *velocity -= displacement * RUBBER_BAND_STIFFNESS;
        *velocity *= RUBBER_BAND_DAMPING;
        if (*offset - max_scroll).abs() < OFFSET_EPSILON && velocity.abs() < VELOCITY_EPSILON {
            *offset = max_scroll;
            *velocity = 0.0;
        }
    } else if velocity.abs() < VELOCITY_EPSILON {
        *velocity = 0.0;
    }
}

/// Lifecycle phase for a [`PullToRefreshState`] attached to a scrollable viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PullToRefreshPhase {
    /// No active pull gesture.
    #[default]
    Idle,
    /// User is pulling downward past the top edge (`progress` in `0.0..1.0`).
    Pulling,
    /// Pull distance crossed `threshold_px`; releasing will trigger refresh.
    Armed,
    /// Refresh request dispatched; waiting for app to call [`PullToRefreshState::complete`].
    Refreshing,
}

/// Message emitted when a pull-to-refresh gesture crosses its threshold and releases.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PullToRefreshEvent {
    /// Scrollable container entity that triggered refresh.
    pub target: Entity,
}

/// Pull-to-refresh controller attachable to any [`ScrollView`] entity.
#[derive(Component, Debug, Clone, Copy)]
pub struct PullToRefreshState {
    /// Overscroll pull distance in logical px required to arm refresh (`64 dp` default).
    pub threshold_px: f32,
    /// Normalized pull progress `0.0..=1.0`.
    pub progress: f32,
    /// Current pull-to-refresh phase.
    pub phase: PullToRefreshPhase,
}

impl Default for PullToRefreshState {
    fn default() -> Self {
        Self {
            threshold_px: 64.0,
            progress: 0.0,
            phase: PullToRefreshPhase::Idle,
        }
    }
}

impl PullToRefreshState {
    /// Marks an active refresh finished so the indicator collapses smoothly.
    pub const fn complete(&mut self) {
        self.phase = PullToRefreshPhase::Idle;
        self.progress = 0.0;
    }
}

/// State for the scroll view widget.
#[derive(Component, Debug, Default)]
pub struct ScrollState {
    /// Vertical scroll offset.
    pub offset_y: f32,
    /// Vertical scroll velocity for momentum.
    pub velocity_y: f32,
    /// Horizontal scroll offset.
    pub offset_x: f32,
    /// Horizontal scroll velocity for momentum.
    pub velocity_x: f32,
}

impl ScrollState {
    /// Returns `true` when kinetic momentum or negative overscroll is still settling.
    #[must_use]
    pub fn is_moving(&self) -> bool {
        self.velocity_y.abs() >= VELOCITY_EPSILON
            || self.velocity_x.abs() >= VELOCITY_EPSILON
            || self.offset_y < -OFFSET_EPSILON
            || self.offset_x < -OFFSET_EPSILON
    }
}

/// Scroll view component.
#[derive(Debug)]
pub struct ScrollView<C: WidgetTuple> {
    /// Modifier.
    pub modifier: Modifier,
    /// Children.
    pub children: C,
}

impl Default for ScrollView<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl ScrollView<()> {
    /// Creates a new instance.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
            children: (),
        }
    }
}

impl<C: WidgetTuple> ScrollView<C> {
    /// Children.
    pub fn children<C2: WidgetTuple>(self, children: C2) -> ScrollView<C2> {
        ScrollView {
            modifier: self.modifier,
            children,
        }
    }
}

impl<C: WidgetTuple> HasModifier for ScrollView<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Scroll content component.
#[derive(Component, Debug)]
pub struct ScrollContent;

/// Hovered component.
#[derive(Component, Debug)]
pub struct Hovered;

impl<C: WidgetTuple> Widget for ScrollView<C> {
    fn spawn(mut self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let (content_padding, content_row_gap, content_col_gap) =
            self.modifier.take_content_padding_and_gaps();
        let mut cmd = parent.spawn((
            Node {
                overflow: Overflow::clip_y(),
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_grow: 1.0,
                ..default()
            },
            ScrollState::default(),
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::ScrollView)
                .label("Scroll View"),
            Name::new("ScrollView"),
        ));
        self.modifier.apply(&mut cmd);
        let outer = cmd.id();

        let inner = parent
            .commands()
            .spawn((
                ScrollContent,
                Node {
                    position_type: PositionType::Absolute,
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    padding: content_padding,
                    row_gap: content_row_gap,
                    column_gap: content_col_gap,
                    ..default()
                },
                Name::new("ScrollContent"),
            ))
            .with_children(|content| {
                self.children.spawn_all(content, env);
            })
            .id();

        parent.commands().entity(outer).add_child(inner);

        parent.commands().entity(outer).observe(
            move |trigger: On<'_, '_, PointerDrag>,
                  mut q: Query<'_, '_, (&mut ScrollState, &Node)>| {
                if let Ok((mut state, node)) = q.get_mut(trigger.event_target()) {
                    if matches!(node.overflow.y, OverflowAxis::Clip | OverflowAxis::Scroll) {
                        state.offset_y -= trigger.event().delta.y;
                        state.velocity_y = -trigger.event().delta.y;
                    }
                    if matches!(node.overflow.x, OverflowAxis::Clip | OverflowAxis::Scroll) {
                        state.offset_x -= trigger.event().delta.x;
                        state.velocity_x = -trigger.event().delta.x;
                    }
                }
            },
        );

        parent.commands().entity(outer).observe(
            move |_: On<'_, '_, PointerOver>, mut commands: Commands<'_, '_>| {
                commands.entity(outer).insert(Hovered);
            },
        );

        parent.commands().entity(outer).observe(
            move |_: On<'_, '_, PointerOut>, mut commands: Commands<'_, '_>| {
                commands.entity(outer).remove::<Hovered>();
            },
        );

        outer
    }
}

/// Vut scroll plugin component.
#[derive(Debug)]
pub struct VutScrollPlugin;

impl Plugin for VutScrollPlugin {
    fn build(&self, app: &mut App) {
        use bevy::ecs::schedule::common_conditions::any_with_component;
        app.add_message::<PullToRefreshEvent>();
        app.add_systems(
            Update,
            (
                (
                    sync_scroll_content,
                    handle_scroll_wheel,
                    handle_scroll_touch,
                )
                    .run_if(any_with_component::<ScrollState>),
                update_virtual_list.run_if(any_with_component::<VirtualListState>),
            ),
        );
        app.add_systems(
            FixedUpdate,
            scroll_momentum.run_if(any_with_component::<ScrollState>),
        );
    }
}

const TOUCH_FLICK_FRAME_SCALE: f32 = 1.0 / 60.0;

fn point_inside_ui_node(pos: Vec2, computed: &ComputedNode, transform: &UiGlobalTransform) -> bool {
    let size = logical_node_size(computed);
    let center = transform.translation;
    let half = size * 0.5;
    pos.x >= center.x - half.x
        && pos.x <= center.x + half.x
        && pos.y >= center.y - half.y
        && pos.y <= center.y + half.y
}

const MAX_SCROLL_ANCESTOR_HOPS: u8 = 48;

fn has_ignored_ancestor(
    entity: Entity,
    parents: &Query<'_, '_, &ChildOf>,
    pickables: &Query<'_, '_, &Pickable>,
) -> bool {
    let mut cur = Some(entity);
    let mut hops: u8 = 0;
    while let Some(ent) = cur {
        if pickables.get(ent).is_ok_and(|p| *p == Pickable::IGNORE) {
            return true;
        }
        hops = hops.saturating_add(1);
        if hops > MAX_SCROLL_ANCESTOR_HOPS {
            break;
        }
        cur = parents.get(ent).map_or(None, |p| Some(p.0));
    }
    false
}

type ScrollTouchQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Node,
        &'static mut ScrollState,
        Option<&'static mut PullToRefreshState>,
        Option<(&'static ComputedNode, &'static UiGlobalTransform)>,
    ),
>;

#[derive(bevy::ecs::system::SystemParam)]
struct ScrollTouchFilter<'w, 's> {
    nav_hosts: Query<'w, 's, &'static crate::navigator::NavigatorHost>,
    parents: Query<'w, 's, &'static ChildOf>,
    pickables: Query<'w, 's, &'static Pickable>,
}

fn handle_scroll_touch(
    mut gestures: MessageReader<'_, '_, crate::touch::TouchGestureMessage>,
    filter: ScrollTouchFilter<'_, '_>,
    mut q: ScrollTouchQuery<'_, '_>,
    mut refresh_out: MessageWriter<'_, PullToRefreshEvent>,
    mut announcer: Option<ResMut<'_, crate::accessibility::A11yAnnouncer>>,
) {
    if gestures.is_empty() {
        return;
    }
    if filter.nav_hosts.iter().any(|h| h.preview_slot.is_some()) {
        gestures.clear();
        return;
    }
    for gesture in gestures.read() {
        match *gesture {
            crate::touch::TouchGestureMessage::DragMoved {
                position,
                delta,
                vertical,
                ..
            } => {
                for (entity, node, mut state, ptr_opt, bounds_opt) in &mut q {
                    if has_ignored_ancestor(entity, &filter.parents, &filter.pickables) {
                        continue;
                    }
                    let hit = bounds_opt.is_none_or(|(c, gt)| {
                        logical_node_size(c).length_squared() <= 1.0
                            || point_inside_ui_node(position, c, gt)
                    });
                    if !hit {
                        continue;
                    }
                    if vertical
                        && matches!(node.overflow.y, OverflowAxis::Clip | OverflowAxis::Scroll)
                    {
                        state.offset_y -= delta.y;
                        state.velocity_y = -delta.y;
                    } else if !vertical
                        && matches!(node.overflow.x, OverflowAxis::Clip | OverflowAxis::Scroll)
                    {
                        state.offset_x -= delta.x;
                        state.velocity_x = -delta.x;
                    }
                    if let Some(mut ptr) = ptr_opt
                        && ptr.phase != PullToRefreshPhase::Refreshing
                    {
                        let pull = (-state.offset_y).max(0.0);
                        let thresh = ptr.threshold_px.max(16.0);
                        ptr.progress = (pull / thresh).clamp(0.0, 1.0);
                        ptr.phase = if pull >= thresh {
                            PullToRefreshPhase::Armed
                        } else if pull > 2.0 {
                            PullToRefreshPhase::Pulling
                        } else {
                            PullToRefreshPhase::Idle
                        };
                    }
                }
            }
            crate::touch::TouchGestureMessage::DragEnded {
                position,
                velocity,
                vertical,
                ..
            } => {
                for (entity, node, mut state, ptr_opt, bounds_opt) in &mut q {
                    if has_ignored_ancestor(entity, &filter.parents, &filter.pickables) {
                        continue;
                    }
                    let hit = bounds_opt.is_none_or(|(c, gt)| {
                        logical_node_size(c).length_squared() <= 1.0
                            || point_inside_ui_node(position, c, gt)
                    });
                    if !hit {
                        continue;
                    }
                    if vertical
                        && matches!(node.overflow.y, OverflowAxis::Clip | OverflowAxis::Scroll)
                    {
                        state.velocity_y = -velocity.y * TOUCH_FLICK_FRAME_SCALE;
                    } else if !vertical
                        && matches!(node.overflow.x, OverflowAxis::Clip | OverflowAxis::Scroll)
                    {
                        state.velocity_x = -velocity.x * TOUCH_FLICK_FRAME_SCALE;
                    }
                    if let Some(mut ptr) = ptr_opt {
                        if ptr.phase == PullToRefreshPhase::Armed {
                            ptr.phase = PullToRefreshPhase::Refreshing;
                            ptr.progress = 1.0;
                            refresh_out.write(PullToRefreshEvent { target: entity });
                            if let Some(ref mut a) = announcer {
                                a.0.polite("Refreshing");
                            }
                        } else if ptr.phase != PullToRefreshPhase::Refreshing {
                            ptr.phase = PullToRefreshPhase::Idle;
                            ptr.progress = 0.0;
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn scroll_momentum(
    mut q: Query<'_, '_, (Entity, &mut ScrollState, &Children)>,
    inner_q: Query<'_, '_, &ComputedNode, With<ScrollContent>>,
    outer_q: Query<'_, '_, &ComputedNode>,
) {
    for (outer_entity, mut state, children) in &mut q {
        let mut content_size = Vec2::ZERO;
        for child in children.iter() {
            if let Ok(computed_node) = inner_q.get(child) {
                content_size = logical_node_size(computed_node);
                break;
            }
        }

        let viewport_size = if let Ok(computed_node) = outer_q.get(outer_entity) {
            logical_node_size(computed_node)
        } else {
            Vec2::ZERO
        };

        // Skip boundary rubber-banding until layout has measured non-zero geometry so initial or
        // Navigator-restored scroll offsets are not wiped on pre-layout or headless frames.
        let unmeasured = viewport_size == Vec2::ZERO && content_size == Vec2::ZERO;
        if unmeasured
            && state.offset_y >= 0.0
            && state.offset_x >= 0.0
            && state.velocity_y.abs() < VELOCITY_EPSILON
            && state.velocity_x.abs() < VELOCITY_EPSILON
        {
            continue;
        }

        let max_scroll_y = if unmeasured {
            state.offset_y.max(0.0)
        } else {
            (content_size.y - viewport_size.y).max(0.0)
        };
        let max_scroll_x = if unmeasured {
            state.offset_x.max(0.0)
        } else {
            (content_size.x - viewport_size.x).max(0.0)
        };

        let y_in_bounds = state.offset_y >= 0.0 && state.offset_y <= max_scroll_y;
        let x_in_bounds = state.offset_x >= 0.0 && state.offset_x <= max_scroll_x;
        let y_idle = state.velocity_y.abs() < VELOCITY_EPSILON && y_in_bounds;
        let x_idle = state.velocity_x.abs() < VELOCITY_EPSILON && x_in_bounds;

        if y_idle && x_idle {
            if state.velocity_y != 0.0 {
                state.velocity_y = 0.0;
            }
            if state.velocity_x != 0.0 {
                state.velocity_x = 0.0;
            }
            continue;
        }

        if !y_idle {
            let mut offset_y = state.offset_y;
            let mut velocity_y = state.velocity_y;
            step_scroll_axis(&mut offset_y, &mut velocity_y, max_scroll_y);
            state.offset_y = offset_y;
            state.velocity_y = velocity_y;
        }

        if !x_idle {
            let mut offset_x = state.offset_x;
            let mut velocity_x = state.velocity_x;
            step_scroll_axis(&mut offset_x, &mut velocity_x, max_scroll_x);
            state.offset_x = offset_x;
            state.velocity_x = velocity_x;
        }
    }
}

fn handle_scroll_wheel(
    mut events: MessageReader<'_, '_, bevy::input::mouse::MouseWheel>,
    mut q: Query<'_, '_, &mut ScrollState, With<Hovered>>,
) {
    let mut delta_x = 0.0;
    let mut delta_y = 0.0;
    for event in events.read() {
        match event.unit {
            bevy::input::mouse::MouseScrollUnit::Line => {
                delta_x += event.x * WHEEL_LINE_SCROLL_PX;
                delta_y += event.y * WHEEL_LINE_SCROLL_PX;
            }
            bevy::input::mouse::MouseScrollUnit::Pixel => {
                delta_x += event.x;
                delta_y += event.y;
            }
        }
    }
    if delta_x == 0.0 && delta_y == 0.0 {
        return;
    }
    for mut state in &mut q {
        state.offset_y -= delta_y;
        state.offset_x -= delta_x;
    }
}

fn sync_scroll_content(
    outer_q: Query<'_, '_, (&ScrollState, &Children), Changed<ScrollState>>,
    mut inner_q: Query<'_, '_, &mut Node, With<ScrollContent>>,
) {
    for (state, children) in &outer_q {
        let next_top = Val::Px(if state.offset_y.is_finite() {
            -state.offset_y
        } else {
            0.0
        });
        let next_left = Val::Px(if state.offset_x.is_finite() {
            -state.offset_x
        } else {
            0.0
        });
        for &child in children {
            if let Ok(mut node) = inner_q.get_mut(child)
                && (node.as_ref().top != next_top || node.as_ref().left != next_left)
            {
                node.top = next_top;
                node.left = next_left;
            }
        }
    }
}

/// State for virtualized lists.
#[derive(Component, Debug)]
pub struct VirtualListState {
    /// Count.
    pub count: usize,
    /// Item height.
    pub item_height: f32,
    /// Visible range.
    pub visible_range: std::ops::Range<usize>,
    /// Env.
    pub env: VutEnvironment,
    /// Contiguous ring buffer of spawned entities anchored at `visible_range.start`.
    pub spawned_items: VecDeque<Entity>,
}

impl VirtualListState {
    /// Returns the spawned entity for item `index` in `O(1)` time, if currently materialized.
    #[must_use]
    pub fn item_entity(&self, index: usize) -> Option<Entity> {
        if self.visible_range.contains(&index) {
            self.spawned_items
                .get(index - self.visible_range.start)
                .copied()
        } else {
            None
        }
    }
}

/// Virtual item builder fn type definition.
pub type VirtualItemBuilderFn =
    dyn Fn(usize, &mut Commands<'_, '_>, Entity, &VutEnvironment) -> Entity + Send + Sync;

/// Builder for virtualized items.
#[derive(Component)]
pub struct VirtualListBuilder {
    /// Builder.
    pub builder: Box<VirtualItemBuilderFn>,
}

impl std::fmt::Debug for VirtualListBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VirtualListBuilder").finish_non_exhaustive()
    }
}

/// A widget tuple that lazily evaluates items for virtualization.
pub struct ItemBuilder<F> {
    /// Count.
    pub count: usize,
    /// Item height.
    pub item_height: f32,
    /// Builder.
    pub builder: F,
}

impl<F> std::fmt::Debug for ItemBuilder<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ItemBuilder")
            .field("count", &self.count)
            .field("item_height", &self.item_height)
            .finish_non_exhaustive()
    }
}

#[inline]
#[expect(
    clippy::cast_precision_loss,
    reason = "virtual list item offsets and total heights are expressed in f32 UI pixels"
)]
const fn usize_to_f32(value: usize) -> f32 {
    value as f32
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "virtual list index is clamped non-negative before conversion to usize"
)]
const fn non_negative_f32_to_usize(value: f32) -> usize {
    value.max(0.0) as usize
}

impl<F> WidgetTuple for ItemBuilder<F>
where
    F: Fn(usize, &mut Commands<'_, '_>, Entity, &VutEnvironment) -> Entity + Send + Sync + 'static,
{
    type Entities = Entity;

    fn spawn_all(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
    ) -> Self::Entities {
        parent
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    height: Val::Px(usize_to_f32(self.count) * self.item_height.max(0.0)),
                    ..default()
                },
                VirtualListState {
                    count: self.count,
                    item_height: self.item_height,
                    visible_range: 0..0,
                    env: env.clone(),
                    spawned_items: VecDeque::new(),
                },
                VirtualListBuilder {
                    builder: Box::new(self.builder),
                },
                Name::new("VirtualList"),
            ))
            .id()
    }

    fn spawn_all_track(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
        entities: &mut Vec<Entity>,
    ) {
        entities.push(self.spawn_all(parent, env));
    }
}

fn spawn_virtual_item(
    index: usize,
    item_height: f32,
    list_entity: Entity,
    env: &VutEnvironment,
    builder: &VirtualListBuilder,
    commands: &mut Commands<'_, '_>,
) -> Entity {
    let item_entity = (builder.builder)(index, commands, list_entity, env);
    commands.entity(list_entity).add_child(item_entity);

    let item_top = Val::Px(usize_to_f32(index) * item_height);
    commands
        .entity(item_entity)
        .entry::<Node>()
        .and_modify(move |mut node| {
            node.position_type = PositionType::Absolute;
            node.top = item_top;
            if matches!(node.width, Val::Auto) {
                node.width = Val::Percent(100.0);
            }
            if matches!(node.height, Val::Auto) {
                node.height = Val::Px(item_height);
            }
        })
        .or_insert_with(move || Node {
            position_type: PositionType::Absolute,
            top: item_top,
            width: Val::Percent(100.0),
            height: Val::Px(item_height),
            ..default()
        });
    item_entity
}

fn update_virtual_list(
    mut commands: Commands<'_, '_>,
    scroll_q: Query<'_, '_, (&ScrollState, &ComputedNode)>,
    content_q: Query<'_, '_, &ChildOf, With<ScrollContent>>,
    mut list_q: Query<'_, '_, (Entity, &mut VirtualListState, &VirtualListBuilder, &ChildOf)>,
    children_q: Query<'_, '_, &Children>,
) {
    for (list_entity, mut state, builder, list_parent) in &mut list_q {
        if !state.item_height.is_finite() || state.item_height <= 0.0 {
            continue;
        }
        let Ok(content_parent) = content_q.get(list_parent.parent()) else {
            continue;
        };
        let Ok((scroll_state, computed_node)) = scroll_q.get(content_parent.parent()) else {
            continue;
        };

        let viewport_height = logical_node_size(computed_node).y;
        let offset_y = scroll_state.offset_y;

        let first_index = non_negative_f32_to_usize((offset_y / state.item_height).floor());
        let last_index =
            non_negative_f32_to_usize(((offset_y + viewport_height) / state.item_height).ceil());

        let first_index = first_index.min(state.count);
        let last_index = last_index.min(state.count).max(first_index);

        let new_range = first_index..last_index;

        if new_range != state.visible_range {
            let item_height = state.item_height;
            let old_range = state.visible_range.clone();
            let has_overlap = !old_range.is_empty()
                && !new_range.is_empty()
                && new_range.start < old_range.end
                && old_range.start < new_range.end
                && state.spawned_items.len() == old_range.len();

            if has_overlap {
                let mut cur_start = old_range.start;
                let mut cur_end = old_range.end;
                while cur_start < new_range.start {
                    if let Some(entity) = state.spawned_items.pop_front() {
                        despawn_recursive(entity, &mut commands, &children_q);
                    }
                    cur_start += 1;
                }
                while cur_end > new_range.end {
                    if let Some(entity) = state.spawned_items.pop_back() {
                        despawn_recursive(entity, &mut commands, &children_q);
                    }
                    cur_end -= 1;
                }
                let env = state.env.clone();
                for index in (new_range.start..cur_start).rev() {
                    let item_entity = spawn_virtual_item(
                        index,
                        item_height,
                        list_entity,
                        &env,
                        builder,
                        &mut commands,
                    );
                    state.spawned_items.push_front(item_entity);
                }
                for index in cur_end..new_range.end {
                    let item_entity = spawn_virtual_item(
                        index,
                        item_height,
                        list_entity,
                        &env,
                        builder,
                        &mut commands,
                    );
                    state.spawned_items.push_back(item_entity);
                }
            } else {
                while let Some(entity) = state.spawned_items.pop_front() {
                    despawn_recursive(entity, &mut commands, &children_q);
                }
                let env = state.env.clone();
                for index in new_range.clone() {
                    let item_entity = spawn_virtual_item(
                        index,
                        item_height,
                        list_entity,
                        &env,
                        builder,
                        &mut commands,
                    );
                    state.spawned_items.push_back(item_entity);
                }
            }

            state.visible_range = new_range;
        }
    }
}

fn despawn_recursive(
    entity: Entity,
    commands: &mut Commands<'_, '_>,
    children_query: &Query<'_, '_, &Children>,
) {
    if let Ok(children) = children_query.get(entity) {
        for child in children.iter() {
            despawn_recursive(child, commands, children_query);
        }
    }
    commands.entity(entity).try_despawn();
}

#[cfg(test)]
mod tests {
    use bevy::input::mouse::{MouseScrollUnit, MouseWheel};

    use super::*;

    #[test]
    fn test_scroll_momentum_hidpi_logical_bounds_and_idle_no_mutation() {
        let mut app = App::new();
        app.add_systems(Update, (scroll_momentum, sync_scroll_content).chain());

        // 2x HiDPI: physical viewport 400px -> logical 200px; physical content 1000px -> logical 500px;
        // logical max_scroll_y = 300.0 (not 600.0).
        let inner = app
            .world_mut()
            .spawn((
                ScrollContent,
                Node::default(),
                ComputedNode {
                    size: Vec2::new(400.0, 1000.0),
                    inverse_scale_factor: 0.5,
                    ..default()
                },
            ))
            .id();
        let outer = app
            .world_mut()
            .spawn((
                ScrollState {
                    offset_y: 450.0, // Overscrolled beyond logical max_scroll_y (300.0)
                    ..default()
                },
                ComputedNode {
                    size: Vec2::new(400.0, 400.0),
                    inverse_scale_factor: 0.5,
                    ..default()
                },
            ))
            .add_child(inner)
            .id();

        app.update();
        let state_after = app.world().get::<ScrollState>(outer).unwrap();
        // Should clamp to logical max_scroll_y + MAX_OVERSCROLL_PX = 380.0 and pull back negatively.
        assert!(
            state_after.offset_y <= 300.0 + MAX_OVERSCROLL_PX + 1e-3,
            "2x HiDPI overscroll must clamp against logical max_scroll=300, got {}",
            state_after.offset_y
        );
        assert!(
            state_after.velocity_y < 0.0,
            "Overscroll beyond logical max_scroll must receive pull-back force"
        );

        // Now place at rest inside bounds and run two updates: idle frame must not dirty ScrollState or Node.
        {
            let mut state = app.world_mut().get_mut::<ScrollState>(outer).unwrap();
            state.offset_y = 100.0;
            state.velocity_y = 0.0;
            state.offset_x = 0.0;
            state.velocity_x = 0.0;
        }
        app.update(); // Syncs Node::top = -100.0

        app.world_mut().clear_trackers();
        app.world_mut().run_schedule(Update); // Idle frame
        let state_ref = app.world().entity(outer).get_ref::<ScrollState>().unwrap();
        assert!(
            !state_ref.is_changed(),
            "Idle scroll_momentum frame must not mutate ScrollState"
        );
        let node_ref = app.world().entity(inner).get_ref::<Node>().unwrap();
        assert!(
            !node_ref.is_changed(),
            "Idle sync_scroll_content frame must not mutate ScrollContent Node"
        );
    }

    #[test]
    fn test_handle_scroll_wheel_branches_pixel_vs_line() {
        let mut app = App::new();
        app.add_message::<MouseWheel>();
        app.add_systems(Update, handle_scroll_wheel);

        let outer = app
            .world_mut()
            .spawn((ScrollState::default(), Hovered))
            .id();

        app.world_mut().write_message(MouseWheel {
            unit: MouseScrollUnit::Pixel,
            x: 0.0,
            y: -15.0,
            phase: bevy::input::touch::TouchPhase::Moved,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        assert!((app.world().get::<ScrollState>(outer).unwrap().offset_y - 15.0).abs() < 1e-4);

        app.world_mut().write_message(MouseWheel {
            unit: MouseScrollUnit::Line,
            x: 0.0,
            y: -2.0,
            phase: bevy::input::touch::TouchPhase::Moved,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        assert!(
            (app.world().get::<ScrollState>(outer).unwrap().offset_y
                - (15.0 + 2.0 * WHEEL_LINE_SCROLL_PX))
                .abs()
                < 1e-4
        );
    }

    #[test]
    fn test_virtual_list_guards_zero_item_height_and_merges_existing_node() {
        let mut app = App::new();
        app.add_systems(Update, update_virtual_list);

        // Zero item_height must safely skip without NaN/panic or spawning items.
        let zero_outer = app
            .world_mut()
            .spawn((
                ScrollState::default(),
                ComputedNode {
                    size: Vec2::new(300.0, 200.0),
                    inverse_scale_factor: 1.0,
                    ..default()
                },
            ))
            .id();
        let zero_content = app.world_mut().spawn(ScrollContent).id();
        let zero_list = app
            .world_mut()
            .spawn((
                VirtualListState {
                    count: 50,
                    item_height: 0.0,
                    visible_range: 0..0,
                    env: VutEnvironment::default(),
                    spawned_items: VecDeque::new(),
                },
                VirtualListBuilder {
                    builder: Box::new(|_, commands, _, _| commands.spawn(Node::default()).id()),
                },
            ))
            .id();
        app.world_mut()
            .entity_mut(zero_outer)
            .add_child(zero_content);
        app.world_mut()
            .entity_mut(zero_content)
            .add_child(zero_list);

        // Positive item_height with user-configured Node padding/flex_direction must preserve user fields.
        let valid_outer = app
            .world_mut()
            .spawn((
                ScrollState::default(),
                ComputedNode {
                    size: Vec2::new(600.0, 200.0), // 2x HiDPI -> logical height 100px -> 4 items of 25px
                    inverse_scale_factor: 0.5,
                    ..default()
                },
            ))
            .id();
        let valid_content = app.world_mut().spawn(ScrollContent).id();
        let valid_list = app
            .world_mut()
            .spawn((
                VirtualListState {
                    count: 100,
                    item_height: 25.0,
                    visible_range: 0..0,
                    env: VutEnvironment::default(),
                    spawned_items: VecDeque::new(),
                },
                VirtualListBuilder {
                    builder: Box::new(|_, commands, _, _| {
                        commands
                            .spawn(Node {
                                padding: UiRect::all(Val::Px(12.0)),
                                flex_direction: FlexDirection::Row,
                                ..default()
                            })
                            .id()
                    }),
                },
            ))
            .id();
        app.world_mut()
            .entity_mut(valid_outer)
            .add_child(valid_content);
        app.world_mut()
            .entity_mut(valid_content)
            .add_child(valid_list);

        app.update();

        assert!(
            app.world()
                .get::<VirtualListState>(zero_list)
                .unwrap()
                .spawned_items
                .is_empty()
        );

        let list_state = app.world().get::<VirtualListState>(valid_list).unwrap();
        assert_eq!(list_state.visible_range, 0..4);
        let item_2 = list_state.item_entity(2).unwrap();
        let item_node = app.world().get::<Node>(item_2).unwrap();
        assert_eq!(item_node.position_type, PositionType::Absolute);
        assert_eq!(item_node.top, Val::Px(50.0));
        assert_eq!(
            item_node.padding,
            UiRect::all(Val::Px(12.0)),
            "VirtualList must merge top into existing Node rather than wiping user padding"
        );
        assert_eq!(item_node.flex_direction, FlexDirection::Row);
    }

    #[test]
    fn test_virtual_list_vecdeque_sliding_window_transitions() {
        let mut app = App::new();
        app.add_systems(Update, update_virtual_list);
        let outer = app
            .world_mut()
            .spawn((
                ScrollState::default(),
                ComputedNode {
                    size: Vec2::new(600.0, 200.0),
                    inverse_scale_factor: 0.5,
                    ..default()
                },
            ))
            .id();
        let content = app.world_mut().spawn(ScrollContent).id();
        let list = app
            .world_mut()
            .spawn((
                VirtualListState {
                    count: 100,
                    item_height: 25.0,
                    visible_range: 0..0,
                    env: VutEnvironment::default(),
                    spawned_items: VecDeque::new(),
                },
                VirtualListBuilder {
                    builder: Box::new(|_, commands, _, _| commands.spawn(Node::default()).id()),
                },
            ))
            .id();
        app.world_mut().entity_mut(outer).add_child(content);
        app.world_mut().entity_mut(content).add_child(list);

        app.update();
        let item_2 = app
            .world()
            .get::<VirtualListState>(list)
            .unwrap()
            .item_entity(2)
            .unwrap();

        // Scroll down (overlapping window)
        app.world_mut()
            .get_mut::<ScrollState>(outer)
            .unwrap()
            .offset_y = 50.0;
        app.update();
        let after_down = app.world().get::<VirtualListState>(list).unwrap();
        assert_eq!(after_down.visible_range, 2..6);
        assert_eq!(after_down.spawned_items.len(), 4);
        assert_eq!(after_down.item_entity(2), Some(item_2));
        assert!(after_down.item_entity(1).is_none());

        // Scroll up (overlapping window)
        app.world_mut()
            .get_mut::<ScrollState>(outer)
            .unwrap()
            .offset_y = 25.0;
        app.update();
        let after_up = app.world().get::<VirtualListState>(list).unwrap();
        assert_eq!(after_up.visible_range, 1..5);
        assert_eq!(after_up.item_entity(2), Some(item_2));
        assert!(after_up.item_entity(5).is_none());

        // Non-overlapping jump
        app.world_mut()
            .get_mut::<ScrollState>(outer)
            .unwrap()
            .offset_y = 1000.0;
        app.update();
        let after_jump = app.world().get::<VirtualListState>(list).unwrap();
        assert_eq!(after_jump.visible_range, 40..44);
        assert_eq!(after_jump.spawned_items.len(), 4);
        assert!(after_jump.item_entity(40).is_some());
        assert!(after_jump.item_entity(2).is_none());

        // Empty range (past end of count)
        app.world_mut()
            .get_mut::<ScrollState>(outer)
            .unwrap()
            .offset_y = 5000.0;
        app.update();
        let after_empty = app.world().get::<VirtualListState>(list).unwrap();
        assert!(after_empty.visible_range.is_empty());
        assert!(after_empty.spawned_items.is_empty());
    }
}
