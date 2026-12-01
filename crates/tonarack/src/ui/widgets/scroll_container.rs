use bevy::prelude::*;
use vut::Interaction;

/// Wheel scroll delta in logical screen pixels per line notch.
const WHEEL_SCROLL_MULTIPLIER: f32 = 50.0;
/// Minimum clamped `UiScale` denominator when converting screen wheel deltas to unscaled `Val::Px`.
const MIN_SCROLL_UI_SCALE: f32 = 0.20;
/// Maximum clamped `UiScale` denominator when converting screen wheel deltas to unscaled `Val::Px`.
const MAX_SCROLL_UI_SCALE: f32 = 5.0;
/// Normalized half-extent of a Bevy `RelativeCursorPosition` node box (`[-0.5, 0.5]`).
const NORMALIZED_CURSOR_HALF_EXTENT: f32 = 0.5;
/// Minimum visual scroll-thumb height in unscaled pixels.
const MIN_SCROLL_THUMB_HEIGHT_PX: f32 = 24.0;
/// Vertical margin inset from top and bottom of the scroll track in unscaled pixels.
const SCROLL_THUMB_TRACK_MARGIN_PX: f32 = 4.0;
/// Minimum positional change before mutating `Node::top` or `Node::height`.
const STYLE_UPDATE_EPS_PX: f32 = 0.1;
/// Minimum visible ratio floor ensuring tiny thumbs remain readable.
const MIN_VISIBLE_RATIO: f32 = 0.05;
/// Exponential friction decay rate (`1/s`) for smooth kinetic touch-scroll coasting.
const SCROLL_INERTIA_DECAY_RATE: f32 = 8.0;
/// Velocity floor (`px/s`) below which kinetic scroll snaps cleanly to `0.0` (zero idle churn).
const SCROLL_VELOCITY_STOP_PX_PER_SEC: f32 = 2.0;
/// Maximum clamped frame delta (`s`) for inertial integration and velocity estimation.
const MAX_SCROLL_DT_SECS: f32 = 0.1;
/// Minimum frame delta (`s`) required to sample drag fling velocity safely.
const MIN_VELOCITY_SAMPLE_DT_SECS: f32 = 1e-4;
/// Maximum clamped launch velocity (`px/s`) preventing runaway flings on slow frames.
const MAX_SCROLL_FLING_VELOCITY_PX_PER_SEC: f32 = 4_000.0;
/// Exponential moving-average weight applied to instantaneous drag velocity.
const DRAG_VELOCITY_SMOOTH_ALPHA: f32 = 0.65;

/// Screen-pixel drag threshold distinguishing a deliberate scroll swipe from a card tap.
pub const SCROLL_TAP_SLOP_PX: f32 = 8.0;

/// Component enabling vertical wheel and kinetic touch/drag scrolling inside a clipped UI container.
#[derive(Component, Default, Debug, Reflect)]
#[reflect(Component)]
pub struct ScrollContainer {
    /// Current scroll offset in unscaled `Val::Px` (`<= 0.0`).
    pub scroll_offset: f32,
    /// Optional explicit fallback content height in unscaled `Val::Px`.
    pub content_height: Option<f32>,
    /// Whether the container is currently being touch/pointer-dragged.
    #[reflect(ignore)]
    pub is_dragging: bool,
    /// Inertial vertical scroll velocity in unscaled `px/s` after finger release.
    #[reflect(ignore)]
    pub velocity_y: f32,
    /// Cumulative vertical logical-pixel motion during the current or just-released drag.
    #[reflect(ignore)]
    pub drag_travel_px: f32,
}

impl ScrollContainer {
    /// Returns `true` when the active or just-finished touch gesture scrolled past tap slop.
    #[must_use]
    pub const fn exceeded_tap_slop(&self) -> bool {
        self.drag_travel_px >= SCROLL_TAP_SLOP_PX
    }
}

/// Optional marker for a thin vertical scroll-position indicator child inside a [`ScrollContainer`].
#[derive(Component, Default, Debug, Clone, Copy, Reflect)]
#[reflect(Component)]
pub struct ScrollThumb;

/// Plugin managing [`ScrollContainer`] input and optional [`ScrollThumb`] indicators.
#[derive(Debug)]
pub struct ScrollContainerPlugin;

impl Plugin for ScrollContainerPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<ScrollContainer>()
            .register_type::<ScrollThumb>()
            .add_systems(
                Update,
                (
                    handle_scroll_containers,
                    sync_scroll_thumbs.after(handle_scroll_containers),
                ),
            );
    }
}

type ScrollContainerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut ScrollContainer,
        &'static Children,
        Option<&'static Interaction>,
        Option<&'static bevy::ui::RelativeCursorPosition>,
        Option<&'static ComputedNode>,
    ),
>;

type ContentNodeQuery<'w, 's> =
    Query<'w, 's, (&'static mut Node, Option<&'static ComputedNode>), Without<ScrollThumb>>;

type ScrollThumbSyncParentQuery<'w, 's> = Query<
    'w,
    's,
    (
        Ref<'static, ScrollContainer>,
        &'static Children,
        Ref<'static, ComputedNode>,
    ),
>;

/// Returns `true` when `rcp` points inside a visible (non-zero-size) UI container.
#[must_use]
pub fn is_relative_cursor_inside(
    rcp: &bevy::ui::RelativeCursorPosition,
    computed: Option<&ComputedNode>,
) -> bool {
    if computed.is_some_and(|c| c.size().x <= 0.0 || c.size().y <= 0.0) {
        return false;
    }
    if rcp.cursor_over() {
        return true;
    }
    // Headless/synthetic UI tests populate `rcp.normalized` directly inside `[-0.5, 0.5]`
    // while `ui_focus_system` leaves `rcp.cursor_over == false`; live out-of-bounds cursors
    // fall strictly outside `[-0.5, 0.5]`.
    rcp.normalized.is_some_and(|p| {
        p.x.abs() <= NORMALIZED_CURSOR_HALF_EXTENT && p.y.abs() <= NORMALIZED_CURSOR_HALF_EXTENT
    })
}

type ScrollInputResources<'w> = (
    Res<'w, ButtonInput<MouseButton>>,
    Res<'w, bevy::input::touch::Touches>,
    Option<Res<'w, UiScale>>,
    Option<Res<'w, Time>>,
);

/// Handles wheel, drag, and inertial touch-scroll coasting in consistent unscaled `Val::Px`
/// across `UiScale` and `HiDPI`, snapping cleanly to `0.0` below `2.0 px/s` for zero idle churn.
pub fn handle_scroll_containers(
    mut scroll_query: ScrollContainerQuery,
    mut node_query: ContentNodeQuery,
    mut scroll_events: MessageReader<bevy::input::mouse::MouseWheel>,
    (mouse_button, touches, ui_scale, time): ScrollInputResources,
    delta_state: Res<crate::ui::widgets::widget_interactions::WidgetInputDelta>,
) {
    let scale = ui_scale.map_or(1.0, |s| {
        if s.0.is_finite() && s.0 > 0.0 {
            s.0.clamp(MIN_SCROLL_UI_SCALE, MAX_SCROLL_UI_SCALE)
        } else {
            1.0
        }
    });
    let inv_ui_scale = 1.0 / scale;
    let raw_dt = time.as_deref().map_or(0.0, Time::delta_secs);
    let dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, MAX_SCROLL_DT_SECS)
    } else {
        0.0
    };

    let mut wheel_delta = 0.0;
    for event in scroll_events.read() {
        let screen_px = match event.unit {
            bevy::input::mouse::MouseScrollUnit::Line => event.y * WHEEL_SCROLL_MULTIPLIER,
            bevy::input::mouse::MouseScrollUnit::Pixel => event.y,
        };
        if screen_px.is_finite() {
            wheel_delta += screen_px * inv_ui_scale;
        }
    }

    let is_pointer_down =
        mouse_button.pressed(MouseButton::Left) || touches.iter().next().is_some();
    let just_released =
        mouse_button.just_released(MouseButton::Left) || touches.any_just_released();
    let any_active_motion = scroll_query
        .iter()
        .any(|(_, s, ..)| s.is_dragging || s.velocity_y.abs() > 0.0);

    if wheel_delta == 0.0 && !is_pointer_down && !just_released && !any_active_motion {
        return;
    }

    let drag_delta = if delta_state.delta.y.is_finite() {
        delta_state.delta.y * inv_ui_scale
    } else {
        0.0
    };
    let pointer_down_now =
        mouse_button.just_pressed(MouseButton::Left) || touches.any_just_pressed();
    let decay = if dt > 0.0 {
        (-SCROLL_INERTIA_DECAY_RATE * dt).exp()
    } else {
        1.0
    };

    for (_, mut scroll, children, opt_interaction, opt_cursor_pos, container_computed) in
        &mut scroll_query
    {
        let is_hovered = check_hovered(opt_cursor_pos, opt_interaction, container_computed);

        if is_hovered && pointer_down_now {
            if !scroll.is_dragging {
                scroll.is_dragging = true;
            }
            scroll.drag_travel_px = 0.0;
            if scroll.velocity_y != 0.0 {
                scroll.velocity_y = 0.0;
            }
        }

        if scroll.is_dragging && delta_state.delta.y.is_finite() {
            scroll.drag_travel_px += delta_state.delta.y.abs();
        }

        if just_released && scroll.is_dragging {
            scroll.is_dragging = false;
            if !scroll.velocity_y.is_finite()
                || scroll.velocity_y.abs() < SCROLL_VELOCITY_STOP_PX_PER_SEC
            {
                scroll.velocity_y = 0.0;
            }
        }

        if scroll.is_dragging {
            if drag_delta != 0.0 && dt >= MIN_VELOCITY_SAMPLE_DT_SECS {
                let inst_vel = (drag_delta / dt).clamp(
                    -MAX_SCROLL_FLING_VELOCITY_PX_PER_SEC,
                    MAX_SCROLL_FLING_VELOCITY_PX_PER_SEC,
                );
                scroll.velocity_y = scroll.velocity_y * (1.0 - DRAG_VELOCITY_SMOOTH_ALPHA)
                    + inst_vel * DRAG_VELOCITY_SMOOTH_ALPHA;
            } else if dt > 0.0 && scroll.velocity_y != 0.0 {
                let held_still = scroll.velocity_y * decay;
                scroll.velocity_y = if held_still.abs() < SCROLL_VELOCITY_STOP_PX_PER_SEC {
                    0.0
                } else {
                    held_still
                };
            }

            let final_delta = compute_scroll_delta(is_hovered, true, wheel_delta, drag_delta);
            if final_delta != 0.0 {
                apply_scroll_offset(
                    &mut scroll,
                    children,
                    container_computed,
                    &mut node_query,
                    final_delta,
                );
            }
        } else if is_hovered && wheel_delta != 0.0 {
            if scroll.velocity_y != 0.0 {
                scroll.velocity_y = 0.0;
            }
            apply_scroll_offset(
                &mut scroll,
                children,
                container_computed,
                &mut node_query,
                wheel_delta,
            );
        } else if scroll.velocity_y != 0.0 {
            if !scroll.velocity_y.is_finite()
                || scroll.velocity_y.abs() < SCROLL_VELOCITY_STOP_PX_PER_SEC
            {
                scroll.velocity_y = 0.0;
            } else if dt > 0.0 {
                let prev_offset = scroll.scroll_offset;
                let coast_delta = scroll.velocity_y * dt;
                apply_scroll_offset(
                    &mut scroll,
                    children,
                    container_computed,
                    &mut node_query,
                    coast_delta,
                );
                let hit_boundary = (scroll.scroll_offset - prev_offset).abs() <= f32::EPSILON
                    && coast_delta.abs() > f32::EPSILON;
                let next_vel = scroll.velocity_y * decay;
                scroll.velocity_y =
                    if hit_boundary || next_vel.abs() < SCROLL_VELOCITY_STOP_PX_PER_SEC {
                        0.0
                    } else {
                        next_vel
                    };
            }
        }
    }
}

/// Converts a [`ComputedNode`]'s physical pixel height into unscaled logical UI pixels.
#[must_use]
const fn logical_height_px(computed: &ComputedNode) -> f32 {
    computed.size().y * computed.inverse_scale_factor
}

fn check_hovered(
    opt_cursor_pos: Option<&bevy::ui::RelativeCursorPosition>,
    opt_interaction: Option<&Interaction>,
    computed: Option<&ComputedNode>,
) -> bool {
    if computed.is_some_and(|c| c.size().x <= 0.0 || c.size().y <= 0.0) {
        return false;
    }
    if let Some(rcp) = opt_cursor_pos
        && is_relative_cursor_inside(rcp, computed)
    {
        return true;
    }
    opt_interaction.is_some_and(|i| {
        matches!(
            *i,
            crate::Interaction::Hovered | crate::Interaction::Pressed
        )
    })
}

const fn compute_scroll_delta(
    is_hovered: bool,
    is_dragging: bool,
    wheel_delta: f32,
    drag_delta: f32,
) -> f32 {
    let mut delta = 0.0;
    if is_hovered {
        delta += wheel_delta;
    }
    if is_dragging {
        delta += drag_delta;
    }
    delta
}

fn apply_scroll_offset(
    scroll: &mut ScrollContainer,
    children: &Children,
    container_computed: Option<&ComputedNode>,
    node_query: &mut ContentNodeQuery,
    delta: f32,
) {
    let viewport_height = container_computed.map_or(0.0, logical_height_px);
    let content_height = resolve_content_height(scroll, children, node_query);
    let overflow = (content_height - viewport_height).max(0.0);
    let base_offset = if scroll.scroll_offset.is_finite() {
        scroll.scroll_offset
    } else {
        0.0
    };
    let next_offset = (base_offset + delta).clamp(-overflow, 0.0);
    if (next_offset - scroll.scroll_offset).abs() > f32::EPSILON
        || !scroll.scroll_offset.is_finite()
    {
        scroll.scroll_offset = next_offset;
    }

    if let Some(&child_entity) = children.first()
        && let Ok((mut node, _)) = node_query.get_mut(child_entity)
    {
        let current_top = match node.top {
            Val::Px(v) => v,
            _ => f32::NAN,
        };
        if !current_top.is_finite() || (current_top - next_offset).abs() > STYLE_UPDATE_EPS_PX {
            node.top = Val::Px(next_offset);
        }
    }
}

fn resolve_content_height(
    scroll: &ScrollContainer,
    children: &Children,
    node_query: &ContentNodeQuery,
) -> f32 {
    let measured = if let Some(&child) = children.first()
        && let Ok((_, Some(c))) = node_query.get(child)
    {
        logical_height_px(c)
    } else {
        0.0
    };
    match scroll.content_height {
        Some(explicit) if measured > 0.0 => measured.max(explicit),
        Some(explicit) => explicit,
        None => measured,
    }
}

/// Updates any optional [`ScrollThumb`] indicator inside a [`ScrollContainer`] on offset/layout changes.
fn sync_scroll_thumbs(
    parents: ScrollThumbSyncParentQuery,
    content_q: Query<Ref<ComputedNode>, Without<ScrollThumb>>,
    mut thumb_q: Query<&mut Node, With<ScrollThumb>>,
) {
    for (scroll, children, container_computed) in &parents {
        let Some(thumb_entity) = children.iter().find(|&c| thumb_q.contains(c)) else {
            continue;
        };
        let content_ref = if let Some(&first) = children.first()
            && let Ok(c_ref) = content_q.get(first)
        {
            Some(c_ref)
        } else {
            None
        };
        let content_changed = content_ref.as_ref().is_some_and(DetectChanges::is_changed);
        if !scroll.is_changed() && !container_computed.is_changed() && !content_changed {
            continue;
        }

        let Ok(mut thumb_node) = thumb_q.get_mut(thumb_entity) else {
            continue;
        };
        let viewport_h = logical_height_px(&container_computed);
        let measured_h = content_ref.map_or(0.0, |c| logical_height_px(&c));
        let content_h = scroll
            .content_height
            .map_or(measured_h, |exp| measured_h.max(exp));
        let overflow = content_h - viewport_h;
        let track_h = (viewport_h - SCROLL_THUMB_TRACK_MARGIN_PX * 2.0).max(0.0);

        if viewport_h <= 0.0 || overflow <= 1.0 || track_h <= MIN_SCROLL_THUMB_HEIGHT_PX {
            if thumb_node.display != Display::None {
                thumb_node.display = Display::None;
            }
            continue;
        }

        let visible_ratio = (viewport_h / content_h).clamp(MIN_VISIBLE_RATIO, 1.0);
        let thumb_h = (track_h * visible_ratio).clamp(MIN_SCROLL_THUMB_HEIGHT_PX, track_h);
        let scroll_progress = (-scroll.scroll_offset / overflow).clamp(0.0, 1.0);
        let thumb_top =
            SCROLL_THUMB_TRACK_MARGIN_PX + scroll_progress * (track_h - thumb_h).max(0.0);

        let needs_update = thumb_node.display != Display::Flex
            || !matches!(thumb_node.height, Val::Px(h) if (h - thumb_h).abs() <= STYLE_UPDATE_EPS_PX)
            || !matches!(thumb_node.top, Val::Px(t) if (t - thumb_top).abs() <= STYLE_UPDATE_EPS_PX);
        if needs_update {
            thumb_node.display = Display::Flex;
            thumb_node.height = Val::Px(thumb_h);
            thumb_node.top = Val::Px(thumb_top);
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::{
        input::mouse::{MouseScrollUnit, MouseWheel},
        ui::RelativeCursorPosition,
    };

    use super::*;
    use crate::ui::widgets::widget_interactions::WidgetInputDelta;

    fn setup_scroll_test_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(bevy::input::InputPlugin)
            .init_resource::<WidgetInputDelta>()
            .add_plugins(ScrollContainerPlugin);
        app
    }

    #[test]
    fn test_cursor_outside_bounds_does_not_hover_or_scroll() {
        let mut app = setup_scroll_test_app();

        let child = app
            .world_mut()
            .spawn((
                Node {
                    top: Val::Px(0.0),
                    ..default()
                },
                ComputedNode {
                    size: Vec2::new(300.0, 500.0),
                    inverse_scale_factor: 1.0,
                    ..default()
                },
            ))
            .id();

        let container = app
            .world_mut()
            .spawn((
                Node::default(),
                ScrollContainer::default(),
                Interaction::None,
                RelativeCursorPosition {
                    cursor_over: false,
                    normalized: Some(Vec2::new(2.0, 2.0)),
                },
                ComputedNode {
                    size: Vec2::new(300.0, 200.0),
                    inverse_scale_factor: 1.0,
                    ..default()
                },
            ))
            .add_child(child)
            .id();

        app.world_mut().write_message(MouseWheel {
            unit: MouseScrollUnit::Pixel,
            x: 0.0,
            y: -80.0,
            phase: bevy::input::touch::TouchPhase::Moved,
            window: Entity::PLACEHOLDER,
        });
        app.update();

        let scroll = app.world().get::<ScrollContainer>(container).unwrap();
        assert!(scroll.scroll_offset.abs() < 1e-6);
        assert_eq!(app.world().get::<Node>(child).unwrap().top, Val::Px(0.0));
    }

    #[test]
    fn test_zero_height_computed_node_does_not_hover() {
        let rcp = RelativeCursorPosition {
            cursor_over: true,
            normalized: Some(Vec2::ZERO),
        };
        let zero_computed = ComputedNode {
            size: Vec2::new(300.0, 0.0),
            inverse_scale_factor: 1.0,
            ..default()
        };
        assert!(!check_hovered(
            Some(&rcp),
            Some(&Interaction::Hovered),
            Some(&zero_computed)
        ));

        let visible_computed = ComputedNode {
            size: Vec2::new(300.0, 120.0),
            inverse_scale_factor: 1.0,
            ..default()
        };
        assert!(check_hovered(
            Some(&rcp),
            Some(&Interaction::None),
            Some(&visible_computed)
        ));
    }

    #[test]
    fn test_hidpi_inverse_scale_factor_computes_logical_overflow() {
        let mut app = setup_scroll_test_app();

        let child = app
            .world_mut()
            .spawn((
                Node {
                    top: Val::Px(0.0),
                    ..default()
                },
                ComputedNode {
                    size: Vec2::new(600.0, 1000.0),
                    inverse_scale_factor: 0.5,
                    ..default()
                },
            ))
            .id();

        let container = app
            .world_mut()
            .spawn((
                Node::default(),
                ScrollContainer::default(),
                Interaction::None,
                RelativeCursorPosition {
                    cursor_over: true,
                    normalized: Some(Vec2::ZERO),
                },
                ComputedNode {
                    size: Vec2::new(600.0, 400.0),
                    inverse_scale_factor: 0.5,
                    ..default()
                },
            ))
            .add_child(child)
            .id();

        app.world_mut().write_message(MouseWheel {
            unit: MouseScrollUnit::Pixel,
            x: 0.0,
            y: -1000.0,
            phase: bevy::input::touch::TouchPhase::Moved,
            window: Entity::PLACEHOLDER,
        });
        app.update();

        let scroll = app.world().get::<ScrollContainer>(container).unwrap();
        assert!((scroll.scroll_offset - (-300.0)).abs() < 1e-3);
        assert_eq!(app.world().get::<Node>(child).unwrap().top, Val::Px(-300.0));
    }

    #[test]
    fn test_kinetic_touch_scroll_coasts_exponentially_and_snaps_to_zero() {
        let mut app = setup_scroll_test_app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
        app.update();

        let child = app
            .world_mut()
            .spawn((
                Node {
                    top: Val::Px(0.0),
                    ..default()
                },
                ComputedNode {
                    size: Vec2::new(300.0, 2000.0),
                    inverse_scale_factor: 1.0,
                    ..default()
                },
            ))
            .id();

        let container = app
            .world_mut()
            .spawn((
                Node::default(),
                ScrollContainer {
                    scroll_offset: -100.0,
                    velocity_y: -400.0,
                    ..default()
                },
                Interaction::None,
                ComputedNode {
                    size: Vec2::new(300.0, 300.0),
                    inverse_scale_factor: 1.0,
                    ..default()
                },
            ))
            .add_child(child)
            .id();

        app.update();
        let after_one = app.world().get::<ScrollContainer>(container).unwrap();
        assert!(after_one.scroll_offset < -105.0);
        assert!(after_one.velocity_y < 0.0 && after_one.velocity_y > -400.0);

        for _ in 0..80 {
            app.update();
        }
        let settled = app.world().get::<ScrollContainer>(container).unwrap();
        assert_eq!(
            settled.velocity_y, 0.0,
            "Kinetic scroll must snap cleanly to 0.0 below 2.0 px/s"
        );
    }
}
