pub mod touch;

use bevy::prelude::*;

use crate::{
    Interaction,
    environment::VutEnvironment,
    focus::{FocusManager, next_auto_tab_index, reveal_focus_visible, set_focus_from_pointer},
    style::{HasModifier, Modifier},
    widget::{Widget, WidgetTuple},
};

const MIN_UI_SCALE: f32 = 0.05;
const MAX_SCROLL_DT_SECS: f32 = 0.05;
const REFERENCE_FRAME_RATE_HZ: f32 = 60.0;
const DEFAULT_SCROLL_FRICTION: f32 = 0.92;
const MAX_FRICTION_MULTIPLIER: f32 = 0.999_9;
const DEFAULT_SPRING_K: f32 = 15.0;
const DEFAULT_SCROLL_SPEED: f32 = 50.0;
const SNAP_VELOCITY_THRESHOLD: f32 = 50.0;
const MIN_INERTIA_VELOCITY_SQ: f32 = 0.01;
const SNAP_DISPLACEMENT_EPSILON_PX: f32 = 0.5;
const MAX_SPRING_OVERSCROLL_PX: f32 = 120.0;
const PERCENT_SCALE: f32 = 100.0;
const HALF_SCALE: f32 = 0.5;
const KEYBOARD_SCROLL_STEP_PX: f32 = 40.0;
const KEYBOARD_SCROLL_PAGE_FRACTION: f32 = 0.85;
const SCROLLBAR_FADE_START_SECS: f32 = 1.0;
const SCROLLBAR_FADE_END_SECS: f32 = 2.0;
const SCROLLBAR_BASE_ALPHA: f32 = 0.8;
const SCROLLBAR_HOVER_ALPHA_MAX: f32 = 0.9;
const SCROLLBAR_HOVER_ALPHA_BOOST: f32 = 0.2;
const SCROLLBAR_THUMB_RADIUS_PX: f32 = 3.0;
const SCROLLBAR_TRACK_INSET_PX: f32 = 2.0;
const SCROLLBAR_TRACK_THICKNESS_PX: f32 = 6.0;
const SCROLLBAR_THUMB_LUMA: f32 = 0.8;
const SCROLLBAR_TRACK_BG: Color = Color::srgba(0.0, 0.0, 0.0, 0.1);

/// Core state component for scrolling containers.
#[derive(Component, Debug, Default, Reflect)]
#[reflect(Component)]
pub struct ScrollState {
    /// The current offset (negative vectors scroll content up/left).
    pub offset: Vec2,
    /// Movement velocity for inertia (logical px/s).
    pub velocity: Vec2,
    /// Previous frame offset (used for drag velocity tracking).
    pub prev_offset: Vec2,
    /// Calculated max depth limits based on logical bounding boxes.
    pub max_depth: Vec2,
    /// Whether the user is currently dragging the content.
    pub is_dragging: bool,
    /// Time since last interaction.
    pub idle_time: f32,
    /// Entity of the vertical scrollbar thumb.
    pub v_scrollbar_thumb: Option<Entity>,
    /// Entity of the horizontal scrollbar thumb.
    pub h_scrollbar_thumb: Option<Entity>,
    /// Active single-finger touch identifier currently scrolling this container, if any.
    pub active_touch_id: Option<u64>,
}

impl ScrollState {
    /// Scrolls to a specific target offset.
    pub const fn scroll_to(&mut self, target: Vec2) {
        self.offset = target;
        self.velocity = Vec2::ZERO;
    }
}

/// Marker for the inner content node that gets translated.
#[derive(Component, Debug)]
pub struct ScrollContentFrame;

/// Physics configuration toggle for scrolling behavior.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct ScrollConfig {
    /// Enable inertia after dragging.
    pub enable_inertia: bool,
    /// Enable spring effect at boundaries.
    pub enable_spring: bool,
    /// Speed multiplier per 60 Hz reference frame (default: `0.92`).
    pub friction: f32,
    /// Bounce-back rate in 1/s (default: `15.0`).
    pub spring_k: f32,
    /// `MouseWheel` scale.
    pub scroll_speed: f32,
    /// Snap size for grid snapping.
    pub snap_size: Option<Vec2>,
    /// Allowed scroll direction.
    pub direction: ScrollDirection,
}

impl Default for ScrollConfig {
    fn default() -> Self {
        Self {
            enable_inertia: true,
            enable_spring: true,
            friction: DEFAULT_SCROLL_FRICTION,
            spring_k: DEFAULT_SPRING_K,
            scroll_speed: DEFAULT_SCROLL_SPEED,
            snap_size: None,
            direction: ScrollDirection::Vertical,
        }
    }
}

/// Marker for the dynamic scrollbar thumb.
#[derive(Component, Debug)]
pub struct ScrollbarThumb;

/// Type alias for the scrollbar thumb query to satisfy clippy complexity rules.
pub type ScrollbarThumbQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static mut BackgroundColor,
        &'static Interaction,
    ),
    (With<ScrollbarThumb>, Without<ScrollContentFrame>),
>;

/// Direction of scrolling allowed in a scroll view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum ScrollDirection {
    /// Enable vertical scrolling.
    Vertical,
    /// Enable horizontal scrolling.
    Horizontal,
    /// Enable both vertical and horizontal scrolling.
    Both,
}

/// The layout widget enabling scrolling containers.
#[derive(Debug)]
pub struct ScrollView<C: WidgetTuple = ()> {
    /// Style modifier for the scroll view container.
    pub modifier: Modifier,
    /// Allowed scroll directions.
    pub direction: ScrollDirection,
    /// Child widgets to be scrolled.
    pub children: C,
    /// Physics and behavior configuration.
    pub config: ScrollConfig,
}

impl ScrollView<()> {
    /// Creates a new default vertical scroll view.
    #[must_use]
    pub fn new() -> Self {
        let modifier = Modifier::new()
            .overflow_clip()
            .column()
            .width(Val::Percent(PERCENT_SCALE))
            .height(Val::Percent(PERCENT_SCALE))
            .flex_grow(1.0);

        Self {
            modifier,
            direction: ScrollDirection::Vertical,
            children: (),
            config: ScrollConfig::default(),
        }
    }
}

impl Default for ScrollView<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: WidgetTuple> ScrollView<C> {
    /// Sets the children of the scroll view.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> ScrollView<C2> {
        ScrollView {
            modifier: self.modifier,
            direction: self.direction,
            children,
            config: self.config,
        }
    }

    /// Sets the scroll direction.
    #[must_use]
    pub const fn direction(mut self, direction: ScrollDirection) -> Self {
        self.direction = direction;
        self
    }

    /// Sets the scroll configuration.
    #[must_use]
    pub const fn config(mut self, config: ScrollConfig) -> Self {
        self.config = config;
        self
    }
}

impl<C: WidgetTuple> HasModifier for ScrollView<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[inline]
const fn sanitize_ui_scale(raw_scale: f32) -> f32 {
    if raw_scale.is_finite() {
        raw_scale.max(MIN_UI_SCALE)
    } else {
        1.0
    }
}

#[inline]
const fn sanitize_scroll_dt(dt: f32) -> f32 {
    if dt.is_finite() {
        dt.clamp(0.0, MAX_SCROLL_DT_SECS)
    } else {
        0.0
    }
}

use crate::touch::safe_inv_scale;

#[inline]
const fn sanitize_vec2(v: Vec2) -> Vec2 {
    Vec2::new(
        if v.x.is_finite() { v.x } else { 0.0 },
        if v.y.is_finite() { v.y } else { 0.0 },
    )
}

/// Converts a per-60-Hz-frame friction multiplier into a continuous exponential decay factor
/// `(-friction_rate * safe_dt).exp()`.
fn exponential_friction_decay(friction: f32, safe_dt: f32) -> f32 {
    let safe_friction = if friction.is_finite() {
        friction.clamp(0.0, MAX_FRICTION_MULTIPLIER)
    } else {
        DEFAULT_SCROLL_FRICTION
    };
    if safe_friction <= f32::EPSILON {
        return 0.0;
    }
    let friction_rate = -safe_friction.ln() * REFERENCE_FRAME_RATE_HZ;
    (-friction_rate * safe_dt).exp()
}

impl<C: WidgetTuple> Widget for ScrollView<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                overflow: Overflow::clip(),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            Interaction::default(),
            ScrollState::default(),
            ScrollConfig {
                direction: self.direction,
                ..self.config
            },
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::ScrollView)
                .label("Scroll View"),
            next_auto_tab_index(),
        ));

        self.modifier.apply(&mut cmd);
        let container = cmd.id();
        let direction = self.direction;

        cmd.with_children(|container_builder| {
            container_builder
                .spawn((
                    Node {
                        flex_direction: match direction {
                            ScrollDirection::Vertical => FlexDirection::Column,
                            ScrollDirection::Horizontal | ScrollDirection::Both => {
                                FlexDirection::Row
                            }
                        },
                        width: if direction == ScrollDirection::Horizontal
                            || direction == ScrollDirection::Both
                        {
                            Val::Auto
                        } else {
                            Val::Percent(PERCENT_SCALE)
                        },
                        ..default()
                    },
                    ScrollContentFrame,
                ))
                .with_children(|inner_builder| {
                    self.children.spawn_all(inner_builder, env);
                });
        });

        cmd.commands().entity(container).observe(
            move |_: On<'_, '_, PointerPress>,
                  focus_manager: Option<ResMut<'_, FocusManager>>,
                  mut commands: Commands<'_, '_>| {
                if let Some(mut fm) = focus_manager {
                    set_focus_from_pointer(&mut fm, &mut commands, container);
                }
            },
        );

        cmd.commands().entity(container).observe(
            move |trigger: On<'_, '_, PointerDrag>,
                  mut query: Query<'_, '_, &mut ScrollState>,
                  ui_scale: Option<Res<'_, UiScale>>| {
                if !trigger.delta.is_finite() {
                    return;
                }
                let scale = ui_scale.map_or(1.0, |s| sanitize_ui_scale(s.0));
                if let Ok(mut state) = query.get_mut(container) {
                    let cur = sanitize_vec2(state.as_ref().offset);
                    state.offset = cur + trigger.delta / scale;
                    state.is_dragging = true;
                }
            },
        );

        cmd.commands().entity(container).observe(
            move |_: On<'_, '_, PointerDragEnd>, mut query: Query<'_, '_, &mut ScrollState>| {
                if let Ok(mut state) = query.get_mut(container)
                    && state.as_ref().is_dragging
                {
                    state.is_dragging = false;
                }
            },
        );

        container
    }
}

fn apply_scroll_boundary(
    (mut offset, mut velocity, mut prev_offset): (Vec2, Vec2, Vec2),
    enable_spring: bool,
    safe_dt: f32,
    spring_alpha: f32,
    max_scroll: Vec2,
) -> (Vec2, Vec2, Vec2) {
    if enable_spring {
        let min_overscroll = -max_scroll - Vec2::splat(MAX_SPRING_OVERSCROLL_PX);
        let max_overscroll = Vec2::splat(MAX_SPRING_OVERSCROLL_PX);
        offset = offset.clamp(min_overscroll, max_overscroll);

        let bound_offset = offset.clamp(-max_scroll, Vec2::ZERO);
        let displacement = bound_offset - offset;
        if displacement != Vec2::ZERO {
            if displacement.length() <= SNAP_DISPLACEMENT_EPSILON_PX {
                offset = bound_offset;
                if displacement.x.abs() > 0.0 {
                    velocity.x = 0.0;
                }
                if displacement.y.abs() > 0.0 {
                    velocity.y = 0.0;
                }
            } else if safe_dt > 0.0 {
                // Exponential spring return: strictly bounded within [0, 1], never overshoots.
                offset += displacement * spring_alpha;
                if displacement.x.abs() > f32::EPSILON {
                    velocity.x *= 1.0 - spring_alpha;
                }
                if displacement.y.abs() > f32::EPSILON {
                    velocity.y *= 1.0 - spring_alpha;
                }
                if (bound_offset - offset).length() <= SNAP_DISPLACEMENT_EPSILON_PX {
                    offset = bound_offset;
                    if displacement.x.abs() > f32::EPSILON {
                        velocity.x = 0.0;
                    }
                    if displacement.y.abs() > f32::EPSILON {
                        velocity.y = 0.0;
                    }
                }
            }
            prev_offset = offset;
        }
    } else {
        let clamped = offset.clamp(-max_scroll, Vec2::ZERO);
        if (clamped.x - offset.x).abs() > f32::EPSILON {
            velocity.x = 0.0;
        }
        if (clamped.y - offset.y).abs() > f32::EPSILON {
            velocity.y = 0.0;
        }
        offset = clamped;
        prev_offset = offset;
    }

    (offset, velocity, prev_offset)
}

fn compute_next_scroll_kinematics(
    offset_in: Vec2,
    velocity_in: Vec2,
    prev_offset_in: Vec2,
    is_dragging: bool,
    config: &ScrollConfig,
    safe_dt: f32,
    max_scroll: Vec2,
) -> (Vec2, Vec2, Vec2) {
    let mut offset = sanitize_vec2(offset_in);
    let mut velocity = sanitize_vec2(velocity_in);
    let mut prev_offset = sanitize_vec2(prev_offset_in);

    if is_dragging {
        if safe_dt > 0.0 {
            velocity = sanitize_vec2((offset - prev_offset) / safe_dt);
        }
        return (offset, velocity, offset);
    }

    let safe_spring_k = if config.spring_k.is_finite() {
        config.spring_k.max(0.0)
    } else {
        DEFAULT_SPRING_K
    };
    let decay = exponential_friction_decay(config.friction, safe_dt);
    let spring_alpha = 1.0 - (-safe_spring_k * safe_dt).exp();

    let target_offset_opt = if let Some(snap) = config.snap_size
        && velocity.length() < SNAP_VELOCITY_THRESHOLD
    {
        let mut target = offset;
        if snap.x.is_finite() && snap.x > 0.0 {
            target.x = (target.x / snap.x).round() * snap.x;
        }
        if snap.y.is_finite() && snap.y > 0.0 {
            target.y = (target.y / snap.y).round() * snap.y;
        }
        Some(target.clamp(-max_scroll, Vec2::ZERO))
    } else {
        None
    };

    if let Some(target) = target_offset_opt {
        let diff = target - offset;
        if diff.length() <= SNAP_DISPLACEMENT_EPSILON_PX {
            offset = target;
            velocity = Vec2::ZERO;
        } else if safe_dt > 0.0 {
            offset += diff * spring_alpha;
            velocity *= decay;
            if (target - offset).length() <= SNAP_DISPLACEMENT_EPSILON_PX {
                offset = target;
                velocity = Vec2::ZERO;
            }
        }
        prev_offset = offset;
        return (offset, velocity, prev_offset);
    }

    if config.enable_inertia && velocity.length_squared() > MIN_INERTIA_VELOCITY_SQ {
        if safe_dt > 0.0 {
            offset += velocity * safe_dt;
            velocity *= decay;
            if velocity.length_squared() <= MIN_INERTIA_VELOCITY_SQ {
                velocity = Vec2::ZERO;
            }
            prev_offset = offset;
        }
    } else if velocity != Vec2::ZERO {
        velocity = Vec2::ZERO;
    }

    apply_scroll_boundary(
        (offset, velocity, prev_offset),
        config.enable_spring,
        safe_dt,
        spring_alpha,
        max_scroll,
    )
}

fn spawn_scrollbar_track_and_thumb(
    commands: &mut Commands<'_, '_>,
    container_e: Entity,
    track_node: Node,
) -> Entity {
    let thumb_id = commands
        .spawn((
            Node {
                width: Val::Percent(PERCENT_SCALE),
                height: Val::Percent(PERCENT_SCALE),
                border_radius: BorderRadius::all(Val::Px(SCROLLBAR_THUMB_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(Color::srgba(
                SCROLLBAR_THUMB_LUMA,
                SCROLLBAR_THUMB_LUMA,
                SCROLLBAR_THUMB_LUMA,
                SCROLLBAR_BASE_ALPHA,
            )),
            ScrollbarThumb,
            Interaction::default(),
        ))
        .id();

    let track = commands
        .spawn((track_node, BackgroundColor(SCROLLBAR_TRACK_BG)))
        .add_child(thumb_id)
        .id();

    commands.entity(container_e).add_child(track);
    thumb_id
}

#[derive(Clone, Copy)]
struct ScrollbarThumbUpdate {
    vertical: bool,
    viewport_span: f32,
    content_span: f32,
    max_depth: f32,
    offset: f32,
    base_alpha: f32,
    suppress_hover: bool,
}

fn update_single_scrollbar_thumb(
    thumb_ent: Entity,
    params: ScrollbarThumbUpdate,
    state: &mut Mut<'_, ScrollState>,
    thumb_query: &mut ScrollbarThumbQuery<'_, '_>,
) {
    let Ok((mut thumb_node, mut bg, interaction)) = thumb_query.get_mut(thumb_ent) else {
        return;
    };
    if params.max_depth > 0.0 && params.content_span > f32::EPSILON {
        let visible_ratio = (params.viewport_span / params.content_span).clamp(0.0, 1.0);
        let next_span = Val::Percent(visible_ratio * PERCENT_SCALE);
        let scroll_ratio = (-params.offset / params.max_depth).clamp(0.0, 1.0);
        let max_pos = PERCENT_SCALE - (visible_ratio * PERCENT_SCALE);
        let next_pos = Val::Percent(scroll_ratio * max_pos);
        let node_ref = thumb_node.as_ref();
        if params.vertical {
            if node_ref.height != next_span
                || node_ref.top != next_pos
                || node_ref.display != Display::Flex
            {
                let node_mut = thumb_node.as_mut();
                node_mut.height = next_span;
                node_mut.top = next_pos;
                node_mut.display = Display::Flex;
            }
        } else if node_ref.width != next_span
            || node_ref.left != next_pos
            || node_ref.display != Display::Flex
        {
            let node_mut = thumb_node.as_mut();
            node_mut.width = next_span;
            node_mut.left = next_pos;
            node_mut.display = Display::Flex;
        }

        let mut alpha = params.base_alpha;
        if !params.suppress_hover && *interaction == Interaction::Hovered {
            alpha = SCROLLBAR_HOVER_ALPHA_MAX.min(alpha + SCROLLBAR_HOVER_ALPHA_BOOST);
            if state.as_ref().idle_time != 0.0 {
                state.idle_time = 0.0;
            }
        }
        let next_color = Color::srgba(
            SCROLLBAR_THUMB_LUMA,
            SCROLLBAR_THUMB_LUMA,
            SCROLLBAR_THUMB_LUMA,
            alpha,
        );
        if bg.as_ref().0 != next_color {
            bg.0 = next_color;
        }
    } else if thumb_node.as_ref().display != Display::None {
        thumb_node.display = Display::None;
    }
}

fn update_scrollbar_visuals(
    commands: &mut Commands<'_, '_>,
    ctx: ScrollStepContext,
    state: &mut Mut<'_, ScrollState>,
    content_size: Vec2,
    direction: ScrollDirection,
    thumb_query: &mut ScrollbarThumbQuery<'_, '_>,
) {
    let container_e = ctx.container_e;
    let viewport_size = ctx.viewport_size;
    let suppress_hover = ctx.suppress_hover;
    let s_ref = state.as_ref();
    if (direction == ScrollDirection::Vertical || direction == ScrollDirection::Both)
        && s_ref.v_scrollbar_thumb.is_none()
        && s_ref.max_depth.y > 0.0
    {
        let thumb_id = spawn_scrollbar_track_and_thumb(
            commands,
            container_e,
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(SCROLLBAR_TRACK_INSET_PX),
                top: Val::Px(SCROLLBAR_TRACK_INSET_PX),
                bottom: Val::Px(SCROLLBAR_TRACK_INSET_PX),
                width: Val::Px(SCROLLBAR_TRACK_THICKNESS_PX),
                ..default()
            },
        );
        state.v_scrollbar_thumb = Some(thumb_id);
    }

    let s_ref = state.as_ref();
    if (direction == ScrollDirection::Horizontal || direction == ScrollDirection::Both)
        && s_ref.h_scrollbar_thumb.is_none()
        && s_ref.max_depth.x > 0.0
    {
        let thumb_id = spawn_scrollbar_track_and_thumb(
            commands,
            container_e,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(SCROLLBAR_TRACK_INSET_PX),
                right: Val::Px(SCROLLBAR_TRACK_INSET_PX),
                bottom: Val::Px(SCROLLBAR_TRACK_INSET_PX),
                height: Val::Px(SCROLLBAR_TRACK_THICKNESS_PX),
                ..default()
            },
        );
        state.h_scrollbar_thumb = Some(thumb_id);
    }

    let idle_time = state.as_ref().idle_time;
    let base_alpha = if idle_time < SCROLLBAR_FADE_START_SECS {
        SCROLLBAR_BASE_ALPHA
    } else if idle_time < SCROLLBAR_FADE_END_SECS {
        SCROLLBAR_BASE_ALPHA * (SCROLLBAR_FADE_END_SECS - idle_time)
    } else {
        0.0
    };

    if let Some(v_thumb) = state.as_ref().v_scrollbar_thumb {
        let params = ScrollbarThumbUpdate {
            vertical: true,
            viewport_span: viewport_size.y,
            content_span: content_size.y,
            max_depth: state.as_ref().max_depth.y,
            offset: state.as_ref().offset.y,
            base_alpha,
            suppress_hover,
        };
        update_single_scrollbar_thumb(v_thumb, params, state, thumb_query);
    }

    if let Some(h_thumb) = state.as_ref().h_scrollbar_thumb {
        let params = ScrollbarThumbUpdate {
            vertical: false,
            viewport_span: viewport_size.x,
            content_span: content_size.x,
            max_depth: state.as_ref().max_depth.x,
            offset: state.as_ref().offset.x,
            base_alpha,
            suppress_hover,
        };
        update_single_scrollbar_thumb(h_thumb, params, state, thumb_query);
    }
}

fn point_in_scroll_bounds(pos: Vec2, ugt: &UiGlobalTransform, computed: &ComputedNode) -> bool {
    let inv = safe_inv_scale(computed);
    let logical_size = sanitize_vec2(computed.size() * inv);
    if logical_size.x <= f32::EPSILON || logical_size.y <= f32::EPSILON || !pos.is_finite() {
        return false;
    }
    let logical_center = sanitize_vec2(ugt.translation * inv);
    let top_left = logical_center - logical_size * HALF_SCALE;
    let bottom_right = top_left + logical_size;
    pos.x >= top_left.x && pos.x <= bottom_right.x && pos.y >= top_left.y && pos.y <= bottom_right.y
}

const fn filter_scroll_delta(delta: Vec2, direction: ScrollDirection) -> Vec2 {
    match direction {
        ScrollDirection::Vertical => Vec2::new(0.0, delta.y),
        ScrollDirection::Horizontal => Vec2::new(delta.x, 0.0),
        ScrollDirection::Both => delta,
    }
}

type ScrollContainerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut ScrollState,
        &'static ScrollConfig,
        &'static Children,
        &'static ComputedNode,
        &'static Interaction,
        Option<&'static UiGlobalTransform>,
    ),
>;

type ScrollInputResources<'w> = (
    Res<'w, Time>,
    Option<Res<'w, Touches>>,
    Option<Res<'w, ButtonInput<KeyCode>>>,
    Option<ResMut<'w, FocusManager>>,
    Option<Res<'w, UiScale>>,
    Option<Res<'w, crate::touch::TouchGestureArena>>,
    Option<Res<'w, crate::touch::InputModality>>,
);

fn apply_scroll_touch(
    single_touch: Option<(u64, Vec2, Vec2)>,
    ui_scale_val: f32,
    direction: ScrollDirection,
    container_computed: &ComputedNode,
    ugt_opt: Option<&UiGlobalTransform>,
    state: &mut Mut<'_, ScrollState>,
) -> bool {
    if let Some((touch_id, touch_pos, touch_delta)) = single_touch {
        let already_tracking = state.as_ref().active_touch_id == Some(touch_id);
        let newly_hit = !already_tracking
            && state.as_ref().active_touch_id.is_none()
            && ugt_opt
                .is_some_and(|ugt| point_in_scroll_bounds(touch_pos, ugt, container_computed));
        if already_tracking || newly_hit {
            if !already_tracking {
                state.active_touch_id = Some(touch_id);
            }
            if !state.as_ref().is_dragging {
                state.is_dragging = true;
            }
            let scaled_delta =
                filter_scroll_delta(sanitize_vec2(touch_delta) / ui_scale_val, direction);
            if scaled_delta != Vec2::ZERO {
                let base = sanitize_vec2(state.as_ref().offset);
                state.offset = base + scaled_delta;
            }
            return true;
        }
    } else if state.as_ref().active_touch_id.is_some() {
        state.active_touch_id = None;
        if state.as_ref().is_dragging {
            state.is_dragging = false;
        }
    }
    false
}

fn apply_scroll_keyboard(
    kb: &ButtonInput<KeyCode>,
    viewport_size: Vec2,
    max_depth: Vec2,
    direction: ScrollDirection,
    state: &mut Mut<'_, ScrollState>,
) -> bool {
    let page_y = (viewport_size.y * KEYBOARD_SCROLL_PAGE_FRACTION).max(KEYBOARD_SCROLL_STEP_PX);
    let mut kb_delta = Vec2::ZERO;
    let mut jump_target: Option<Vec2> = None;

    if kb.just_pressed(KeyCode::Home) {
        jump_target = Some(Vec2::ZERO);
    } else if kb.just_pressed(KeyCode::End) {
        jump_target = Some(filter_scroll_delta(-max_depth, direction));
    } else {
        if kb.just_pressed(KeyCode::ArrowUp) {
            kb_delta.y += KEYBOARD_SCROLL_STEP_PX;
        }
        if kb.just_pressed(KeyCode::ArrowDown) {
            kb_delta.y -= KEYBOARD_SCROLL_STEP_PX;
        }
        if kb.just_pressed(KeyCode::PageUp) {
            kb_delta.y += page_y;
        }
        if kb.just_pressed(KeyCode::PageDown) {
            kb_delta.y -= page_y;
        }
    }

    if let Some(target) = jump_target {
        let clamped = target.clamp(-max_depth, Vec2::ZERO);
        if state.as_ref().offset != clamped || state.as_ref().velocity != Vec2::ZERO {
            let s_mut = state.as_mut();
            s_mut.offset = clamped;
            s_mut.prev_offset = clamped;
            s_mut.velocity = Vec2::ZERO;
        }
        return true;
    }

    let filtered = filter_scroll_delta(kb_delta, direction);
    if filtered != Vec2::ZERO {
        let next = (sanitize_vec2(state.as_ref().offset) + filtered).clamp(-max_depth, Vec2::ZERO);
        if state.as_ref().offset != next || state.as_ref().velocity != Vec2::ZERO {
            let s_mut = state.as_mut();
            s_mut.offset = next;
            s_mut.prev_offset = next;
            s_mut.velocity = Vec2::ZERO;
        }
        return true;
    }
    false
}

fn update_scroll_idle_time(active: bool, safe_dt: f32, state: &mut Mut<'_, ScrollState>) {
    let cur_idle = if state.as_ref().idle_time.is_finite() {
        state.as_ref().idle_time.max(0.0)
    } else {
        SCROLLBAR_FADE_END_SECS
    };
    if active {
        if cur_idle != 0.0 || !state.as_ref().idle_time.is_finite() {
            state.idle_time = 0.0;
        }
    } else if cur_idle < SCROLLBAR_FADE_END_SECS && safe_dt > 0.0 {
        state.idle_time = (cur_idle + safe_dt).min(SCROLLBAR_FADE_END_SECS);
    } else if !state.as_ref().idle_time.is_finite() {
        state.idle_time = SCROLLBAR_FADE_END_SECS;
    }
}

#[derive(Clone, Copy)]
struct ScrollStepContext {
    container_e: Entity,
    first_child: Entity,
    viewport_size: Vec2,
    safe_dt: f32,
    suppress_hover: bool,
}

type ScrollContentFrameQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static mut Transform>,
        Option<&'static mut UiTransform>,
        &'static ComputedNode,
    ),
    With<ScrollContentFrame>,
>;

fn sync_scroll_content_and_bars(
    ctx: ScrollStepContext,
    config: &ScrollConfig,
    state: &mut Mut<'_, ScrollState>,
    content_query: &mut ScrollContentFrameQuery<'_, '_>,
    thumb_query: &mut ScrollbarThumbQuery<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    let Ok((content_transform_opt, content_ui_tf_opt, content_computed)) =
        content_query.get_mut(ctx.first_child)
    else {
        return;
    };
    let content_size = sanitize_vec2(content_computed.size() * safe_inv_scale(content_computed));
    let max_scroll = state.as_ref().max_depth;

    let s_ref = state.as_ref();
    let (next_offset, next_vel, next_prev) = compute_next_scroll_kinematics(
        s_ref.offset,
        s_ref.velocity,
        s_ref.prev_offset,
        s_ref.is_dragging,
        config,
        ctx.safe_dt,
        max_scroll,
    );
    if s_ref.offset != next_offset || s_ref.velocity != next_vel || s_ref.prev_offset != next_prev {
        let s_mut = state.as_mut();
        s_mut.offset = next_offset;
        s_mut.velocity = next_vel;
        s_mut.prev_offset = next_prev;
    }

    if let Some(mut content_transform) = content_transform_opt {
        let tf_ref = content_transform.as_ref();
        if tf_ref.translation.x.to_bits() != next_offset.x.to_bits()
            || tf_ref.translation.y.to_bits() != next_offset.y.to_bits()
        {
            let tf_mut = content_transform.as_mut();
            tf_mut.translation.x = next_offset.x;
            tf_mut.translation.y = next_offset.y;
        }
    }
    if let Some(mut ui_tf) = content_ui_tf_opt {
        let next_tr = Val2::px(next_offset.x, next_offset.y);
        if ui_tf.as_ref().translation != next_tr {
            ui_tf.translation = next_tr;
        }
    }

    update_scrollbar_visuals(
        commands,
        ctx,
        state,
        content_size,
        config.direction,
        thumb_query,
    );
}

/// Main physics update for continuous `dt`-exponential inertia, bounded spring clamping,
/// 1-finger touch drag, and keyboard scrolling when focused.
pub fn update_scroll_physics(
    mut commands: Commands<'_, '_>,
    mut container_query: ScrollContainerQuery<'_, '_>,
    mut content_query: ScrollContentFrameQuery<'_, '_>,
    mut thumb_query: ScrollbarThumbQuery<'_, '_>,
    mut scroll_events: Option<MessageReader<'_, '_, bevy::input::mouse::MouseWheel>>,
    (time, touches, keyboard, mut focus_manager, ui_scale, touch_arena, modality): ScrollInputResources<'_>,
) {
    let mut wheel_delta = Vec2::ZERO;
    if let Some(ref mut reader) = scroll_events {
        for event in reader.read() {
            if event.x.is_finite() && event.y.is_finite() {
                wheel_delta += Vec2::new(event.x, event.y);
            }
        }
    }

    let safe_dt = sanitize_scroll_dt(time.delta_secs());
    let ui_scale_val = ui_scale.as_deref().map_or(1.0, |s| sanitize_ui_scale(s.0));
    let suppress_hover = modality.as_deref().is_some_and(|m| m.suppress_hover());
    let arena_active = touch_arena
        .as_deref()
        .is_some_and(|a| a.active_pointer_count() > 0 || a.is_any_captured());
    let focused_entity = focus_manager.as_deref().and_then(|fm| fm.focused_entity);
    let single_touch = if arena_active {
        None
    } else {
        touches.as_deref().and_then(|t| {
            let mut iter = t.iter();
            let first = iter.next()?;
            if iter.next().is_some() {
                None
            } else {
                Some((first.id(), first.position(), first.delta()))
            }
        })
    };

    for (container_e, mut state, config, children, container_computed, interaction, ugt_opt) in
        &mut container_query
    {
        let scroll_speed = if config.scroll_speed.is_finite() {
            config.scroll_speed
        } else {
            DEFAULT_SCROLL_SPEED
        };
        let hovered_wheel = *interaction == Interaction::Hovered && wheel_delta != Vec2::ZERO;
        if hovered_wheel {
            let base = sanitize_vec2(state.as_ref().offset);
            state.offset = base + wheel_delta * scroll_speed;
        }

        let touch_active = if arena_active {
            state.as_ref().active_touch_id.is_some()
        } else {
            apply_scroll_touch(
                single_touch,
                ui_scale_val,
                config.direction,
                container_computed,
                ugt_opt,
                &mut state,
            )
        };

        let viewport_size =
            sanitize_vec2(container_computed.size() * safe_inv_scale(container_computed));
        if let Some(&first_child) = children.first()
            && let Ok((_, _, content_computed)) = content_query.get(first_child)
            && (content_computed.size().x > 0.0 || content_computed.size().y > 0.0)
        {
            let content_size =
                sanitize_vec2(content_computed.size() * safe_inv_scale(content_computed));
            let computed_max = (content_size - viewport_size).max(Vec2::ZERO);
            if state.as_ref().max_depth != computed_max {
                state.max_depth = computed_max;
            }
        }
        let effective_max_depth = state.as_ref().max_depth;

        let keyboard_scrolled = if focused_entity == Some(container_e)
            && let Some(kb) = keyboard.as_deref()
        {
            apply_scroll_keyboard(
                kb,
                viewport_size,
                effective_max_depth,
                config.direction,
                &mut state,
            )
        } else {
            false
        };

        if keyboard_scrolled
            && focus_manager.as_deref().is_some_and(|fm| !fm.focus_visible)
            && let Some(fm) = focus_manager.as_deref_mut()
        {
            reveal_focus_visible(fm);
        }

        let active = hovered_wheel
            || touch_active
            || keyboard_scrolled
            || state.as_ref().is_dragging
            || state.as_ref().velocity.length_squared() > MIN_INERTIA_VELOCITY_SQ;
        update_scroll_idle_time(active, safe_dt, &mut state);

        if let Some(&first_child) = children.first() {
            let ctx = ScrollStepContext {
                container_e,
                first_child,
                viewport_size,
                safe_dt,
                suppress_hover,
            };
            sync_scroll_content_and_bars(
                ctx,
                config,
                &mut state,
                &mut content_query,
                &mut thumb_query,
                &mut commands,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use super::*;
    use crate::{builder::Label, testing::VutTestHarness};

    #[test]
    fn test_scroll_view_drag_divides_by_ui_scale_with_safe_floor() {
        let mut harness = VutTestHarness::new_full();
        harness.app.insert_resource(UiScale(2.0));
        let entity = harness.spawn(ScrollView::new().children(Label::new("Row")));
        harness.simulate_drag(entity, Vec2::new(0.0, -40.0));
        let offset_2x = harness.get::<ScrollState>(entity).offset;
        assert!(
            (offset_2x.y - (-20.0)).abs() < 1e-4,
            "At 2.0x UiScale, -40px window drag must move -20px logical offset, got {offset_2x:?}"
        );

        harness.app.insert_resource(UiScale(0.0));
        harness.simulate_drag(entity, Vec2::new(0.0, -1.0));
        let offset_clamped = harness.get::<ScrollState>(entity).offset;
        assert!(offset_clamped.y.is_finite());
        assert!((offset_clamped.y - (-40.0)).abs() < 1e-4);
    }

    #[test]
    fn test_scroll_inertia_is_dt_exponential_and_spring_never_overshoots() {
        let config = ScrollConfig::default();
        let max_scroll = Vec2::new(1000.0, 1000.0);

        // 1 step at 30 FPS (1/30s) must match 2 steps at 60 FPS (1/60s each).
        let (_, vel_30fps, _) = compute_next_scroll_kinematics(
            Vec2::new(0.0, -500.0),
            Vec2::new(0.0, 200.0),
            Vec2::new(0.0, -500.0),
            false,
            &config,
            1.0 / 30.0,
            max_scroll,
        );
        let (mid_off, mid_vel, mid_prev) = compute_next_scroll_kinematics(
            Vec2::new(0.0, -500.0),
            Vec2::new(0.0, 200.0),
            Vec2::new(0.0, -500.0),
            false,
            &config,
            1.0 / 60.0,
            max_scroll,
        );
        let (_, vel_60fps, _) = compute_next_scroll_kinematics(
            mid_off,
            mid_vel,
            mid_prev,
            false,
            &config,
            1.0 / 60.0,
            max_scroll,
        );
        assert!(
            (vel_30fps.y - vel_60fps.y).abs() < 1e-3,
            "Exponential friction must be frame-rate independent: {vel_30fps:?} vs {vel_60fps:?}"
        );

        // Extreme overscroll (+500px past 0.0) under 5.0s hitch must clamp to <= 120px and
        // converge monotonically back to 0.0 without crossing negative.
        let mut off = Vec2::new(0.0, 500.0);
        let mut vel = Vec2::ZERO;
        let mut prev = off;
        for _ in 0..20 {
            let (next_o, next_v, next_p) = compute_next_scroll_kinematics(
                off,
                vel,
                prev,
                false,
                &config,
                sanitize_scroll_dt(5.0),
                max_scroll,
            );
            assert!(
                next_o.is_finite()
                    && next_v.is_finite()
                    && next_o.y >= 0.0
                    && next_o.y <= MAX_SPRING_OVERSCROLL_PX,
                "Spring overshot bounds: {next_o:?}"
            );
            off = next_o;
            vel = next_v;
            prev = next_p;
        }
        assert_eq!((off.y, vel.y), (0.0, 0.0));
    }

    #[test]
    fn test_update_scroll_physics_hidpi_logical_max_scroll_and_idle_no_churn() {
        let mut app = App::new();
        app.init_resource::<Time>();
        app.add_message::<bevy::input::mouse::MouseWheel>();
        app.add_systems(Update, update_scroll_physics);

        // 2x HiDPI: physical viewport 400x400 -> logical 200x200;
        // physical content 400x1000 -> logical 200x500; logical max_depth = (0, 300).
        let content = app
            .world_mut()
            .spawn((
                ScrollContentFrame,
                Transform::default(),
                ComputedNode {
                    size: Vec2::new(400.0, 1000.0),
                    inverse_scale_factor: 0.5,
                    ..default()
                },
            ))
            .id();
        let container = app
            .world_mut()
            .spawn((
                ScrollState {
                    idle_time: SCROLLBAR_FADE_END_SECS,
                    ..default()
                },
                ScrollConfig::default(),
                Interaction::None,
                ComputedNode {
                    size: Vec2::new(400.0, 400.0),
                    inverse_scale_factor: 0.5,
                    ..default()
                },
            ))
            .add_child(content)
            .id();

        app.update();
        let state = app.world().get::<ScrollState>(container).unwrap();
        assert!(
            (state.max_depth.y - 300.0).abs() < 1e-3,
            "2x HiDPI max_depth.y must be logical 300.0 (not physical 600.0), got {}",
            state.max_depth.y
        );

        // Subsequent idle frame at rest must generate zero ScrollState or Transform churn.
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.world_mut().clear_trackers();
        app.world_mut().run_schedule(Update);
        assert!(
            !app.world()
                .entity(container)
                .get_ref::<ScrollState>()
                .unwrap()
                .is_changed()
        );
        assert!(
            !app.world()
                .entity(content)
                .get_ref::<Transform>()
                .unwrap()
                .is_changed()
        );
    }
}
