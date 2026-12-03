mod systems;
#[cfg(test)]
mod tests;

use core::f32::consts::PI;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
pub use systems::{
    sync_encoder_visual_rotation, update_encoder_animations, update_encoder_momentum,
};

use crate::{
    Interaction,
    accessibility::A11yNode,
    environment::VutEnvironment,
    focus::{FocusManager, OnBlur, next_auto_tab_index},
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
    widgets::input_control::{DirectNumericEntry, spawn_direct_entry_badge},
};

/// Maximum clamped `dt` (seconds) used in encoder momentum and hover/press smoothing.
pub(crate) const MAX_MOMENTUM_DT_SECS: f32 = 0.05;

/// Starting angle for 0% encoder position (-135 degrees / 7:30 o'clock).
const ENCODER_MIN_ANGLE_RAD: f32 = -PI * 0.75;
/// Total angular sweep for 0%..100% encoder range (270 degrees).
const ENCODER_SWEEP_ANGLE_RAD: f32 = PI * 1.5;

/// Touch-friendly diameter of the rotary encoder widget (`48x48` logical px).
pub const ENCODER_SIZE_PX: f32 = 48.0;
const ENCODER_MARGIN_X_PX: f32 = 0.0;
const ENCODER_MARGIN_Y_PX: f32 = 0.0;
const ENCODER_CORNER_RADIUS_PX: f32 = 24.0;
const ENCODER_RING_BORDER_PX: f32 = 1.5;
const ENCODER_RING_BEZEL: Color = Color::srgb(0.38, 0.42, 0.50);
const ENCODER_CAP_BG: Color = Color::srgba(0.062, 0.072, 0.095, 0.99);
const ENCODER_INNER_CAP_INSET_PX: f32 = 4.5;
const ENCODER_INNER_CAP_SIZE_PX: f32 = 39.0;
const ENCODER_INNER_CAP_BORDER_PX: f32 = 0.0;
const ENCODER_INNER_CAP_BG: Color = Color::srgb(0.052, 0.060, 0.078);
const ENCODER_INNER_CAP_RIM: Color = Color::NONE;
const ENCODER_FILL_WIDTH_PX: f32 = 3.0;
const ENCODER_FILL_HEIGHT_PX: f32 = 6.2;
const ENCODER_FILL_LEFT_PX: f32 = (ENCODER_SIZE_PX - ENCODER_FILL_WIDTH_PX) * 0.5;
const ENCODER_FILL_TOP_PX: f32 = 3.2;
const ENCODER_FILL_RADIUS_PX: f32 = 1.5;
/// Radial distance from encoder center `(24, 24)` to the center of the perimeter rim tick.
const ENCODER_NEEDLE_PIVOT_OFFSET_PX: f32 =
    (ENCODER_SIZE_PX * 0.5) - (ENCODER_FILL_TOP_PX + ENCODER_FILL_HEIGHT_PX * 0.5);
pub(super) const AUTOMATION_RING_BASE_WIDTH_PX: f32 = 2.0;

/// Vertical drag distance (logical window px) traversing the full value range at 1x speed.
const FULL_RANGE_TRAVEL_PX: f32 = 160.0;
const MIN_DRAG_DT_SECS: f32 = 0.001;
const DRAG_ACCEL_DIVISOR_PX_PER_SEC: f32 = 900.0;
const MAX_DRAG_ACCELERATION: f32 = 3.0;
const VELOCITY_EMA_PREV_WEIGHT: f32 = 0.65;
const VELOCITY_EMA_NEW_WEIGHT: f32 = 0.35;
const DOUBLE_CLICK_WINDOW_SECS: f32 = 0.3;

/// Entity event emitted when a rotary [`Encoder`] finishes a pointer drag.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct EncoderDragEnded {
    /// Encoder entity whose drag ended.
    #[event_target]
    pub target: Entity,
    /// Value captured when the drag started (useful for touch-revert hooks).
    pub value_at_start: f32,
}

/// Entity event emitted when a rotary [`Encoder`] is double-clicked.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct EncoderDoubleClicked {
    /// Encoder entity that was double-clicked.
    #[event_target]
    pub target: Entity,
}

/// Event triggered to create an automation binding between a track and an encoder.
#[derive(Event, Debug, Clone, Reflect)]
pub struct CreateAutomationBinding {
    /// The index of the track providing automation.
    pub track_index: usize,
    /// The entity of the target encoder.
    pub target_entity: Entity,
    /// The name of the parameter being automated.
    pub param_name: String,
    /// Modulation depth/amount.
    pub amount: f32,
}

/// Automated encoder component.
#[derive(Component, Debug)]
pub struct AutomatedEncoder {
    /// Color.
    pub color: Color,
    /// Track index.
    pub track_index: usize,
    /// Param name.
    pub param_name: String,
    /// Amount.
    pub amount: f32,
}

/// Encoder bind signal component.
#[derive(Component, Debug, Clone)]
pub struct EncoderBindSignal(pub Entity);

/// Marker component for the rotating fill element of an encoder.
#[derive(Component, Debug)]
pub struct EncoderFill;

/// Marker component for the circular border ring of an encoder.
#[derive(Component, Debug)]
pub struct EncoderRing;

/// Marker component for the automation ring overlay of an encoder.
#[derive(Component, Debug)]
pub struct AutomationRing;

/// State component for the `Encoder` widget.
#[derive(Component, Debug)]
pub struct EncoderState {
    /// Minimum value.
    pub min: f32,
    /// Maximum value.
    pub max: f32,
    /// Current value.
    pub current: f32,
    /// Key for state persistence.
    pub state_key: Option<String>,
}

/// Component to store the value at the start of a drag for Touch mode restoration.
#[derive(Component, Debug)]
pub struct EncoderDragState {
    /// Value at start.
    pub value_at_start: f32,
}

/// Component to track the last click time for double-click detection.
#[derive(Component, Debug, Default)]
pub struct EncoderLastClick {
    /// Timestamp of the last click in seconds.
    pub last_click: Option<f32>,
}

/// Component to track momentum velocity for rotary encoders after drag release.
#[derive(Component, Debug, Default, Reflect)]
#[reflect(Component)]
pub struct EncoderMomentum {
    /// Velocity.
    pub velocity: f32,
}

#[inline]
pub(crate) const fn ordered_bounds(min: f32, max: f32) -> (f32, f32) {
    let safe_min = if min.is_finite() { min } else { 0.0 };
    let safe_max = if max.is_finite() { max } else { safe_min + 1.0 };
    if safe_min <= safe_max {
        (safe_min, safe_max)
    } else {
        (safe_max, safe_min)
    }
}

/// Computes the encoder indicator angle in radians from `current` within `[min, max]`.
#[must_use]
pub const fn encoder_angle(current: f32, min: f32, max: f32) -> f32 {
    let (lo, hi) = ordered_bounds(min, max);
    let safe_cur = if current.is_finite() { current } else { lo };
    let range = hi - lo;
    let percent = if range.is_finite() && range > f32::EPSILON {
        ((safe_cur - lo) / range).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ENCODER_MIN_ANGLE_RAD + (percent * ENCODER_SWEEP_ANGLE_RAD)
}

/// Computes the `UiTransform` that rotates `EncoderFill` around the knob center `(20, 20)`.
#[must_use]
pub fn encoder_needle_ui_transform(angle: f32) -> UiTransform {
    let safe_angle = if angle.is_finite() {
        angle
    } else {
        ENCODER_MIN_ANGLE_RAD
    };
    let dx = ENCODER_NEEDLE_PIVOT_OFFSET_PX * safe_angle.sin();
    let dy = ENCODER_NEEDLE_PIVOT_OFFSET_PX * (1.0 - safe_angle.cos());
    UiTransform {
        translation: Val2::px(dx, dy),
        scale: Vec2::ONE,
        rotation: Rot2::radians(safe_angle),
    }
}

/// Updates `A11yNode` numeric and formatted text value only when different.
pub(crate) fn update_a11y_value_if_changed(a11y_opt: Option<Mut<'_, A11yNode>>, value: f32) {
    let Some(mut a11y) = a11y_opt else {
        return;
    };
    let formatted = format!("{value:.1}");
    let same_num = a11y
        .as_ref()
        .value_now
        .is_some_and(|prev| prev.to_bits() == value.to_bits());
    let same_str = a11y.as_ref().value.as_deref() == Some(formatted.as_str());
    if !same_num || !same_str {
        a11y.value_now = Some(value);
        a11y.value = Some(formatted);
    }
}

/// Applies the encoder indicator angle to both `Transform` and `UiTransform` on `EncoderFill`
/// children, skipping mutation when already converged to prevent idle component churn.
pub(crate) fn apply_encoder_fill_rotation(
    children: &Children,
    angle: f32,
    transforms: &mut Query<'_, '_, (&mut Transform, Option<&mut UiTransform>), With<EncoderFill>>,
) {
    let safe_angle = if angle.is_finite() {
        angle
    } else {
        ENCODER_MIN_ANGLE_RAD
    };
    let expected_quat = Quat::from_rotation_z(-safe_angle);
    let expected_ui_tf = encoder_needle_ui_transform(safe_angle);
    for child in children {
        if let Ok((mut tf, ui_transform_opt)) = transforms.get_mut(*child) {
            if tf.as_ref().rotation != expected_quat {
                tf.rotation = expected_quat;
            }
            if let Some(mut ui_transform) = ui_transform_opt
                && *ui_transform.as_ref() != expected_ui_tf
            {
                *ui_transform = expected_ui_tf;
            }
        }
    }
}

/// Mutable handles needed to commit a new [`EncoderState`] value across visuals, a11y, signals,
/// and persistence.
pub(crate) type EncoderCommitTuple<'a> = (
    Mut<'a, EncoderState>,
    Mut<'a, EncoderMomentum>,
    Option<Mut<'a, A11yNode>>,
    Option<&'a Children>,
    Option<&'a EncoderBindSignal>,
    Option<&'a crate::persistence::StateKey>,
);

/// Tuple alias matching the components queried when committing updates to an [`Encoder`].
pub(crate) type EncoderControlQueryData = (
    Option<&'static Interaction>,
    &'static mut EncoderState,
    &'static mut EncoderMomentum,
    Option<&'static mut DirectNumericEntry>,
    Option<&'static EncoderBindSignal>,
    Option<&'static crate::persistence::StateKey>,
    Option<&'static mut A11yNode>,
    Option<&'static Children>,
);

/// Clamps and commits `next` onto an encoder, zeroing momentum and syncing needle rotation,
/// a11y, signal, and persistence state.
pub(crate) fn commit_encoder_value(
    next: f32,
    (mut state, mut momentum, a11y_node, children, bind_signal, state_key): EncoderCommitTuple<'_>,
    transforms: &mut Query<'_, '_, (&mut Transform, Option<&mut UiTransform>), With<EncoderFill>>,
    commands: &mut Commands<'_, '_>,
) {
    let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
    let clamped = if next.is_finite() {
        next.clamp(lo, hi)
    } else {
        lo
    };
    if state.as_ref().current.to_bits() != clamped.to_bits() {
        state.current = clamped;
    }
    if momentum.as_ref().velocity != 0.0 {
        momentum.velocity = 0.0;
    }
    update_a11y_value_if_changed(a11y_node, clamped);
    if let Some(children) = children {
        let angle = encoder_angle(clamped, lo, hi);
        apply_encoder_fill_rotation(children, angle, transforms);
    }
    if let Some(sig) = bind_signal {
        commands.set_signal(sig.0, clamped);
    }
    let resolved_key = state_key
        .map(|k| k.0.as_str())
        .or_else(|| state.as_ref().state_key.as_deref());
    if let Some(key) = resolved_key {
        commands.trigger(crate::persistence::SaveStateKey {
            key: key.to_owned(),
            value: crate::persistence::SerializedValue::Float(clamped),
        });
    }
}

/// A rotary encoder (knob) widget.
#[derive(Debug)]
pub struct Encoder {
    /// Label displayed for the encoder.
    pub label: String,
    /// Minimum value.
    pub min: f32,
    /// Maximum value.
    pub max: f32,
    /// Optional initial value (defaults to `min` when `None`).
    pub initial: Option<f32>,
    /// Signal entity to bind to.
    pub bind: Option<Entity>,
    /// Key for state persistence.
    pub state_key: Option<String>,
    /// Optional semantic accent color for the indicator needle and ring border.
    pub accent_color: Option<Color>,
    /// Whether to render the built-in caption beneath the encoder dial (`true` by default;
    /// set `false` when a composite host widget spawns its own formatted caption).
    pub show_label: bool,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Encoder {
    /// Creates a new `Encoder` with the given label.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        let label_str: String = label.into();
        Self {
            label: label_str.clone(),
            min: 0.0,
            max: 1.0,
            initial: None,
            bind: None,
            state_key: None,
            accent_color: None,
            show_label: true,
            modifier: Modifier::new()
                .size(Val::Px(ENCODER_SIZE_PX), Val::Px(ENCODER_SIZE_PX))
                .margin(UiRect::axes(
                    Val::Px(ENCODER_MARGIN_X_PX),
                    Val::Px(ENCODER_MARGIN_Y_PX),
                ))
                .corner_radius(ENCODER_CORNER_RADIUS_PX)
                .a11y_role(crate::accessibility::A11yRole::SpinButton)
                .a11y_label(label_str),
        }
    }

    /// Sets a custom semantic accent color for the rotary indicator needle and ring border.
    #[must_use]
    pub const fn accent_color(mut self, color: Color) -> Self {
        self.accent_color = Some(color);
        self
    }

    /// Controls whether the built-in label below the dial is rendered (`label` is always retained for accessibility).
    #[must_use]
    pub const fn show_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }

    /// Sets the minimum value.
    #[must_use]
    pub const fn min(mut self, min: f32) -> Self {
        self.min = min;
        self
    }

    /// Sets the maximum value.
    #[must_use]
    pub const fn max(mut self, max: f32) -> Self {
        self.max = max;
        self
    }

    /// Sets the initial value.
    #[must_use]
    pub const fn initial_value(mut self, initial: f32) -> Self {
        self.initial = Some(initial);
        self
    }

    /// Sets the state key for persistence.
    #[must_use]
    pub fn state_key(mut self, key: impl Into<String>) -> Self {
        self.state_key = Some(key.into());
        self
    }

    /// Binds the encoder to a signal.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }
}

impl HasModifier for Encoder {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Encoder query component.
#[derive(bevy::ecs::query::QueryData)]
#[query_data(mutable)]
pub struct EncoderQuery {
    /// State.
    pub state: &'static mut EncoderState,
    /// Accessibility.
    pub a11y: Option<&'static mut A11yNode>,
    /// Automated.
    pub automated: Option<&'static AutomatedEncoder>,
    /// Drag state.
    pub drag_state: Option<&'static EncoderDragState>,
}

impl core::fmt::Debug for EncoderQuery {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("EncoderQuery")
            .field("state", &self.state)
            .field("automated", &self.automated)
            .field("drag_state", &self.drag_state)
            .finish_non_exhaustive()
    }
}

/// Builds the visual child nodes of the encoder (border overlay, fill indicator, automation ring).
fn build_encoder_children(
    p: &mut ChildSpawnerCommands<'_>,
    theme: &ThemeTokens,
    initial_angle: f32,
    accent_color: Option<Color>,
) {
    let mut border_cmd = p.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            position_type: PositionType::Absolute,
            border: UiRect::all(Val::Px(ENCODER_RING_BORDER_PX)),
            border_radius: BorderRadius::all(Val::Percent(50.0)),
            ..default()
        },
        BackgroundColor(ENCODER_CAP_BG),
        EncoderRing,
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        Transform::default(),
        GlobalTransform::default(),
    ));
    if accent_color.is_some() {
        border_cmd.insert(BorderColor::all(ENCODER_RING_BEZEL));
    } else {
        border_cmd
            .insert(BorderColor::all(theme.outline))
            .insert(ThemedColor::BorderOutline);
    }

    p.spawn((
        Node {
            width: Val::Px(ENCODER_INNER_CAP_SIZE_PX),
            height: Val::Px(ENCODER_INNER_CAP_SIZE_PX),
            position_type: PositionType::Absolute,
            left: Val::Px(ENCODER_INNER_CAP_INSET_PX),
            top: Val::Px(ENCODER_INNER_CAP_INSET_PX),
            border: UiRect::all(Val::Px(ENCODER_INNER_CAP_BORDER_PX)),
            border_radius: BorderRadius::all(Val::Percent(50.0)),
            ..default()
        },
        BackgroundColor(ENCODER_INNER_CAP_BG),
        BorderColor::all(ENCODER_INNER_CAP_RIM),
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        Transform::default(),
        GlobalTransform::default(),
    ));

    let (fill_w, fill_h) = if accent_color.is_some() {
        (ENCODER_FILL_WIDTH_PX, ENCODER_FILL_HEIGHT_PX)
    } else {
        (
            ENCODER_FILL_WIDTH_PX.max(4.0),
            ENCODER_FILL_HEIGHT_PX.max(15.0),
        )
    };
    let mut fill_cmd = p.spawn((
        Node {
            width: Val::Px(fill_w),
            height: Val::Px(fill_h),
            position_type: PositionType::Absolute,
            left: Val::Px(ENCODER_FILL_LEFT_PX),
            top: Val::Px(ENCODER_FILL_TOP_PX),
            border_radius: BorderRadius::all(Val::Px(ENCODER_FILL_RADIUS_PX)),
            ..default()
        },
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        Transform::from_rotation(Quat::from_rotation_z(-initial_angle)),
        GlobalTransform::default(),
        encoder_needle_ui_transform(initial_angle),
        EncoderFill,
    ));
    if let Some(accent) = accent_color {
        fill_cmd.insert(BackgroundColor(accent));
    } else {
        fill_cmd
            .insert(BackgroundColor(theme.primary))
            .insert(ThemedColor::BackgroundPrimary);
    }

    p.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            position_type: PositionType::Absolute,
            border: UiRect::all(Val::Px(AUTOMATION_RING_BASE_WIDTH_PX)),
            border_radius: BorderRadius::all(Val::Px(ENCODER_CORNER_RADIUS_PX)),
            ..default()
        },
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        BorderColor::all(Color::NONE),
        AutomationRing,
        Transform::default(),
        GlobalTransform::default(),
    ));

    spawn_direct_entry_badge(p);
}

/// Sets up state persistence observers for the encoder.
fn setup_state_persistence(
    cmd: &mut EntityCommands<'_>,
    state_key: &str,
    widget_entity: Entity,
    bind_signal: Option<Entity>,
) {
    let key = state_key.to_owned();
    let key_for_push = key.clone();
    cmd.insert(crate::persistence::StateKey(key.clone()));
    cmd.observe(
        move |trigger: On<'_, '_, crate::persistence::PushStateKey>,
              mut query: Query<'_, '_, (&mut EncoderState, &Children, Option<&mut A11yNode>)>,
              mut transforms: Query<
            '_,
            '_,
            (&mut Transform, Option<&mut UiTransform>),
            With<EncoderFill>,
        >,
              mut commands: Commands<'_, '_>| {
            if trigger.key != key_for_push {
                return;
            }
            if let Ok((mut state, children, a11y_node)) = query.get_mut(widget_entity)
                && let crate::persistence::SerializedValue::Float(v) = trigger.value
                && v.is_finite()
            {
                if state.as_ref().current.to_bits() != v.to_bits() {
                    state.current = v;
                }
                update_a11y_value_if_changed(a11y_node, v);

                let angle = encoder_angle(v, state.as_ref().min, state.as_ref().max);
                apply_encoder_fill_rotation(children, angle, &mut transforms);

                if let Some(sig) = bind_signal {
                    commands.set_signal(sig, v);
                }
            }
        },
    );

    let key_for_save = key;
    cmd.observe(
        move |_: On<'_, '_, PointerDrag>,
              query: Query<'_, '_, &EncoderState>,
              mut commands: Commands<'_, '_>| {
            if let Ok(state) = query.get(widget_entity)
                && state.current.is_finite()
            {
                commands.trigger(crate::persistence::SaveStateKey {
                    key: key_for_save.clone(),
                    value: crate::persistence::SerializedValue::Float(state.current),
                });
            }
        },
    );
}

/// Computes the new encoder value and updated momentum velocity from a logical vertical pointer
/// delta. `PointerDrag::delta.y` is already expressed in logical window pixels and must never be
/// multiplied by `UiScale`.
pub(super) const fn apply_encoder_drag_delta(
    current: f32,
    prev_velocity: f32,
    min: f32,
    max: f32,
    raw_delta_y: f32,
    raw_dt: f32,
) -> Option<(f32, f32)> {
    if !raw_delta_y.is_finite() {
        return None;
    }
    let (lo, hi) = ordered_bounds(min, max);
    let safe_cur = if current.is_finite() {
        current.clamp(lo, hi)
    } else {
        lo
    };
    let safe_prev_vel = if prev_velocity.is_finite() {
        prev_velocity
    } else {
        0.0
    };

    // Moving up produces a negative pointer delta.y -> positive value increment.
    let delta_y = -raw_delta_y;
    let range = hi - lo;
    if range <= f32::EPSILON {
        return Some((lo, 0.0));
    }
    let dt = if raw_dt.is_finite() {
        raw_dt.max(MIN_DRAG_DT_SECS)
    } else {
        MIN_DRAG_DT_SECS
    };
    let speed = delta_y / dt;
    let acceleration =
        (1.0 + (speed.abs() / DRAG_ACCEL_DIVISOR_PX_PER_SEC)).min(MAX_DRAG_ACCELERATION);

    let delta_val = (delta_y / FULL_RANGE_TRAVEL_PX) * range * acceleration;
    let instant_vel = delta_val / dt;
    let next_vel = if instant_vel.is_finite() {
        safe_prev_vel * VELOCITY_EMA_PREV_WEIGHT + instant_vel * VELOCITY_EMA_NEW_WEIGHT
    } else {
        safe_prev_vel
    };
    let clamped = (safe_cur + delta_val).clamp(lo, hi);
    Some((clamped, if next_vel.is_finite() { next_vel } else { 0.0 }))
}

/// Sets up the continuous vertical `PointerDrag` observer for the encoder.
fn setup_drag_observers(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    min: f32,
    max: f32,
    bind_signal: Option<Entity>,
) {
    cmd.observe(
        move |mut trigger: On<'_, '_, PointerDrag>,
              mut query: Query<
            '_,
            '_,
            (
                &mut EncoderState,
                Option<&mut A11yNode>,
                &mut EncoderMomentum,
                &Children,
            ),
        >,
              mut transforms: Query<
            '_,
            '_,
            (&mut Transform, Option<&mut UiTransform>),
            With<EncoderFill>,
        >,
              time: Res<'_, Time>,
              mut commands: Commands<'_, '_>| {
            trigger.propagate(false);
            let Ok((mut state, a11y_node, mut momentum, children)) = query.get_mut(widget_entity)
            else {
                return;
            };

            let Some((clamped, next_vel)) = apply_encoder_drag_delta(
                state.as_ref().current,
                momentum.as_ref().velocity,
                min,
                max,
                trigger.delta.y,
                time.delta_secs(),
            ) else {
                return;
            };

            if momentum.as_ref().velocity.to_bits() != next_vel.to_bits() {
                momentum.velocity = next_vel;
            }
            if state.as_ref().current.to_bits() != clamped.to_bits() {
                state.current = clamped;
            }

            update_a11y_value_if_changed(a11y_node, clamped);

            let angle = encoder_angle(clamped, state.as_ref().min, state.as_ref().max);
            apply_encoder_fill_rotation(children, angle, &mut transforms);

            if let Some(sig) = bind_signal {
                commands.set_signal(sig, clamped);
            }
        },
    );
}

/// Sets up `PointerDragStart` and `PointerDragEnd` lifecycle observers for the encoder.
fn setup_drag_lifecycle_observers(cmd: &mut EntityCommands<'_>, widget_entity: Entity) {
    cmd.observe(
        move |_: On<'_, '_, PointerDragStart>,
              query: Query<'_, '_, &EncoderState>,
              mut commands: Commands<'_, '_>| {
            if let Ok(state) = query.get(widget_entity) {
                commands.entity(widget_entity).insert((
                    EncoderDragState {
                        value_at_start: state.current,
                    },
                    crate::widgets::UserManipulating,
                ));
            }
        },
    );

    cmd.observe(
        move |_: On<'_, '_, PointerDragEnd>,
              drag_q: Query<'_, '_, Option<&EncoderDragState>>,
              mut commands: Commands<'_, '_>| {
            let start_val = match drag_q.get(widget_entity) {
                Ok(Some(ds)) => ds.value_at_start,
                Ok(None) => f32::NAN,
                Err(err) => {
                    tracing::debug!("EncoderDragEnd on despawned entity {widget_entity:?}: {err}");
                    f32::NAN
                }
            };
            commands
                .entity(widget_entity)
                .try_remove::<EncoderDragState>()
                .try_remove::<crate::widgets::UserManipulating>();
            if start_val.is_finite() {
                commands
                    .entity(widget_entity)
                    .trigger(|target| EncoderDragEnded {
                        target,
                        value_at_start: start_val,
                    });
            }
        },
    );
}

/// Sets up focus (`PointerPress`, `OnBlur`) and double-click direct-entry observers.
fn setup_focus_and_click_observers(cmd: &mut EntityCommands<'_>, widget_entity: Entity) {
    cmd.observe(
        move |mut trigger: On<'_, '_, PointerPress>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            trigger.propagate(false);
            if let Some(mut fm) = focus_manager {
                crate::focus::set_focus_from_pointer(&mut fm, &mut commands, widget_entity);
            }
        },
    );

    cmd.observe(
        move |_: On<'_, '_, OnBlur>, mut query: Query<'_, '_, &mut DirectNumericEntry>| {
            if let Ok(mut entry) = query.get_mut(widget_entity)
                && entry.as_ref().active
            {
                entry.active = false;
                entry.buffer.clear();
            }
        },
    );

    cmd.observe(
        move |trigger: On<'_, '_, PointerClick>,
              time: Option<Res<'_, Time>>,
              mut query: Query<'_, '_, EncoderClickQueryData>,
              mut commands: Commands<'_, '_>| {
            if trigger.button != PointerButton::Primary {
                return;
            }
            let Some(current_time) = time
                .as_deref()
                .map(Time::elapsed_secs)
                .filter(|t| t.is_finite())
            else {
                return;
            };
            let item = match query.get_mut(widget_entity) {
                Ok(found) => found,
                Err(err) => {
                    tracing::trace!("Encoder click target {widget_entity:?} unavailable: {err}");
                    return;
                }
            };
            let (state, mut last_click, mut entry, automated) = item;
            if last_click
                .as_ref()
                .last_click
                .is_some_and(|last| current_time - last < DOUBLE_CLICK_WINDOW_SECS)
            {
                last_click.last_click = None;
                commands
                    .entity(widget_entity)
                    .trigger(|target| EncoderDoubleClicked { target });
                if automated.is_some() {
                    return;
                }
                entry.original_value = state.current;
                entry.buffer.clear();
                entry.active = true;
                return;
            }
            last_click.last_click = Some(current_time);
        },
    );
}

type EncoderClickQueryData = (
    &'static EncoderState,
    &'static mut EncoderLastClick,
    &'static mut DirectNumericEntry,
    Option<&'static AutomatedEncoder>,
);

/// Sets up the signal observer to sync encoder state when the bound signal changes.
fn setup_signal_observer(cmd: &mut EntityCommands<'_>, sig: Entity, widget_entity: Entity) {
    cmd.commands().observe_signal_scoped(
        sig,
        widget_entity,
        move |trigger: On<'_, '_, OnChange<f32>>,
              mut query: Query<'_, '_, (&mut EncoderState, &Children, Option<&mut A11yNode>)>,
              mut transforms: Query<
            '_,
            '_,
            (&mut Transform, Option<&mut UiTransform>),
            With<EncoderFill>,
        >| {
            if !trigger.new_value.is_finite() {
                return;
            }
            if let Ok((mut state, children, a11y_node)) = query.get_mut(widget_entity) {
                let next = trigger.new_value;
                if state.as_ref().current.to_bits() != next.to_bits() {
                    state.current = next;
                }
                update_a11y_value_if_changed(a11y_node, next);

                let angle = encoder_angle(next, state.as_ref().min, state.as_ref().max);
                apply_encoder_fill_rotation(children, angle, &mut transforms);
            }
        },
    );
}

const ENCODER_LABEL_SLOT_WIDTH_PX: f32 = 80.0;

fn spawn_encoder_label(
    parent: &mut ChildSpawnerCommands<'_>,
    label_text: String,
    on_surface: Color,
) {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                bottom: Val::Px(-18.0),
                width: Val::Px(ENCODER_LABEL_SLOT_WIDTH_PX),
                margin: UiRect::left(Val::Px(-ENCODER_LABEL_SLOT_WIDTH_PX * 0.5)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|slot| {
            slot.spawn((
                Text::new(label_text),
                TextFont {
                    font_size: FontSize::Px(10.0),
                    ..default()
                },
                TextColor(on_surface),
                ThemedColor::TextOnSurface,
                TextLayout::new(Justify::Center, LineBreak::NoWrap),
                Pickable::IGNORE,
            ));
        });
}

impl Widget for Encoder {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let (lo, hi) = ordered_bounds(self.min, self.max);
        let initial = self
            .initial
            .filter(|v| v.is_finite())
            .unwrap_or(lo)
            .clamp(lo, hi);
        let initial_angle = encoder_angle(initial, lo, hi);

        let theme = ThemeTokens::default();
        let mut cmd = parent.spawn((
            Node {
                border_radius: BorderRadius::all(Val::Percent(50.0)),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            UiTransform::IDENTITY,
            EncoderState {
                min: lo,
                max: hi,
                current: initial,
                state_key: self.state_key.clone(),
            },
            EncoderMomentum::default(),
            EncoderLastClick::default(),
            Interaction::None,
            bevy::ui::FocusPolicy::Block,
            BackgroundColor(Color::NONE),
        ));
        cmd.insert((
            DirectNumericEntry::default(),
            next_auto_tab_index(),
            crate::touch::TouchTargetMinimum {
                pointer_min: Vec2::splat(36.0),
                touch_min: Vec2::splat(vut_core::MIN_TOUCH_TARGET_PX),
            },
        ));
        if let Some(sig) = self.bind {
            cmd.insert(EncoderBindSignal(sig));
        }

        self.modifier.apply(&mut cmd);
        cmd.insert(
            A11yNode::new(crate::accessibility::A11yRole::SpinButton)
                .label(self.label.clone())
                .value(format!("{initial:.1}"))
                .range(lo, hi, initial),
        );

        let widget_entity = cmd.id();
        let bind_signal = self.bind;

        let accent_color = self.accent_color;
        let show_label = self.show_label;
        let label_text = self.label.clone();
        cmd.with_children(|p| {
            build_encoder_children(p, &theme, initial_angle, accent_color);
            if show_label && !label_text.is_empty() {
                spawn_encoder_label(p, label_text, theme.on_surface);
            }
        });

        if let Some(key) = self.state_key.as_deref() {
            setup_state_persistence(&mut cmd, key, widget_entity, bind_signal);
        }

        setup_drag_observers(&mut cmd, widget_entity, lo, hi, bind_signal);
        setup_drag_lifecycle_observers(&mut cmd, widget_entity);
        setup_focus_and_click_observers(&mut cmd, widget_entity);

        if let Some(sig) = bind_signal {
            setup_signal_observer(&mut cmd, sig, widget_entity);
        }

        widget_entity
    }
}
