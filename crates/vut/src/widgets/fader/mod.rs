pub mod touch;

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    prelude::*,
    ui::{FocusPolicy, RelativeCursorPosition},
};
pub use touch::handle_fader_and_encoder_touch_capture;

use crate::{
    Button, Interaction,
    accessibility::A11yNode,
    environment::VutEnvironment,
    focus::{FocusManager, OnBlur, next_auto_tab_index},
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
    widgets::input_control::{DirectNumericEntry, spawn_direct_entry_badge},
};

const MAX_MOMENTUM_DT_SECS: f32 = 0.05;
const FADER_DEFAULT_WIDTH_PX: f32 = 20.0;
const FADER_DEFAULT_HEIGHT_PX: f32 = 100.0;
const FADER_BORDER_PX: f32 = 1.0;
const FADER_LABEL_FONT_PX: f32 = 10.0;
const FADER_LABEL_BOTTOM_OFFSET_PX: f32 = -12.0;
const MIN_FADER_HEIGHT_PX: f32 = 1.0;
const MIN_DRAG_DT_SECS: f32 = 0.001;
const VELOCITY_EMA_PREV_WEIGHT: f32 = 0.65;
const VELOCITY_EMA_NEW_WEIGHT: f32 = 0.35;
const FADER_MOMENTUM_MIN_VELOCITY: f32 = 10.0;
const FADER_MOMENTUM_REFERENCE_PX: f32 = 100.0;
const FADER_VALUE_EPSILON: f32 = 1e-5;
const FADER_FRICTION_FREE: f32 = 0.95;
const FADER_FRICTION_AT_LIMIT: f32 = 0.80;
const REFERENCE_FRAME_RATE_HZ: f32 = 60.0;
const FADER_ANIM_RATE: f32 = 18.0;
const FADER_FILL_SNAP_PERCENT: f32 = 0.01;
const PERCENT_SCALE: f32 = 100.0;
const FADER_DOUBLE_CLICK_WINDOW_SECS: f32 = 0.30;
const HALF_SCALE: f32 = 0.5;

/// Marker component for the fill element of a fader.
#[derive(Component, Debug)]
pub struct FaderFill;

/// State component for the `Fader` widget.
#[derive(Component, Debug)]
pub struct FaderState {
    /// Minimum value.
    pub min: f32,
    /// Maximum value.
    pub max: f32,
    /// Current value.
    pub current: f32,
}

/// Component to track momentum for faders.
#[derive(Component, Debug, Default)]
pub struct FaderMomentum {
    /// Velocity.
    pub velocity: f32,
}

/// Component to store the bound signal entity.
#[derive(Component, Debug, Clone)]
pub struct FaderBindSignal(pub Entity);

/// Component tracking the last primary press timestamp for double-click / double-tap detection.
#[derive(Component, Debug, Default)]
pub struct FaderLastClick {
    /// Elapsed timestamp of the last primary press in seconds.
    pub last_click: Option<f32>,
}

/// A vertical fader (slider) widget.
#[derive(Debug)]
pub struct Fader {
    /// Label displayed for the fader.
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
    /// Style modifier.
    pub modifier: Modifier,
}

impl Fader {
    /// Creates a new `Fader` with the given label.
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
            modifier: Modifier::new()
                .size(
                    Val::Px(FADER_DEFAULT_WIDTH_PX),
                    Val::Px(FADER_DEFAULT_HEIGHT_PX),
                )
                .border(UiRect::all(Val::Px(FADER_BORDER_PX)))
                .align_end()
                .a11y_role(crate::accessibility::A11yRole::Slider)
                .a11y_label(label_str),
        }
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

    /// Binds the fader to a signal.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }
}

impl HasModifier for Fader {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[inline]
const fn sanitize_momentum_dt(dt: f32) -> f32 {
    if dt.is_finite() {
        dt.clamp(0.0, MAX_MOMENTUM_DT_SECS)
    } else {
        0.0
    }
}

/// Normalizes `(min, max)` into finite `(lo, hi)` with `lo <= hi` so `f32::clamp` never panics.
#[inline]
#[must_use]
pub(crate) const fn ordered_bounds(min: f32, max: f32) -> (f32, f32) {
    let safe_min = if min.is_finite() { min } else { 0.0 };
    let safe_max = if max.is_finite() { max } else { safe_min + 1.0 };
    if safe_min <= safe_max {
        (safe_min, safe_max)
    } else {
        (safe_max, safe_min)
    }
}

use crate::touch::safe_inv_scale;

/// Computes the fill percentage `[0.0, 100.0]` for a fader, safe against zero/non-finite ranges.
#[must_use]
pub(crate) const fn fader_fill_percent(state: &FaderState) -> f32 {
    let (lo, hi) = ordered_bounds(state.min, state.max);
    let range = hi - lo;
    if !range.is_finite() || range <= f32::EPSILON || !state.current.is_finite() {
        return 0.0;
    }
    ((state.current - lo) / range).clamp(0.0, 1.0) * PERCENT_SCALE
}

pub(crate) fn sync_fader_fill_children(
    children: &Children,
    percent: f32,
    fills: &mut Query<'_, '_, &mut Node, With<FaderFill>>,
) {
    let safe_pct = if percent.is_finite() {
        percent.clamp(0.0, PERCENT_SCALE)
    } else {
        0.0
    };
    let next_height = Val::Percent(safe_pct);
    for child in children {
        if let Ok(mut fill_style) = fills.get_mut(*child)
            && fill_style.as_ref().height != next_height
        {
            fill_style.height = next_height;
        }
    }
}

#[inline]
pub(crate) fn update_a11y_value_if_changed(a11y_opt: Option<Mut<'_, A11yNode>>, value: f32) {
    crate::widgets::sync_a11y_f32_1dp(a11y_opt, value);
}

/// Mutable handles needed to commit a new [`FaderState`] value across visuals, a11y, signals,
/// and persistence.
pub(crate) type FaderCommitTuple<'a> = (
    Mut<'a, FaderState>,
    Mut<'a, FaderMomentum>,
    Option<Mut<'a, A11yNode>>,
    Option<&'a Children>,
    Option<&'a FaderBindSignal>,
    Option<&'a crate::persistence::StateKey>,
);

/// Tuple alias matching the components queried when committing updates to a [`Fader`].
pub(crate) type FaderControlQueryData = (
    Option<&'static Interaction>,
    &'static mut FaderState,
    &'static mut FaderMomentum,
    Option<&'static mut DirectNumericEntry>,
    Option<&'static FaderBindSignal>,
    Option<&'static crate::persistence::StateKey>,
    Option<&'static mut A11yNode>,
    Option<&'static Children>,
);

/// Clamps and commits `next` onto a fader, zeroing momentum and syncing fill, a11y, signal,
/// and persistence state.
pub(crate) fn commit_fader_value(
    next: f32,
    (mut state, mut momentum, a11y_node, children, bind_signal, state_key): FaderCommitTuple<'_>,
    fills: &mut Query<'_, '_, &mut Node, With<FaderFill>>,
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
        let percent = fader_fill_percent(state.as_ref());
        sync_fader_fill_children(children, percent, fills);
    }
    if let Some(sig) = bind_signal {
        commands.set_signal(sig.0, clamped);
    }
    if let Some(key) = state_key {
        commands.trigger(crate::persistence::SaveStateKey {
            key: key.0.clone(),
            value: crate::persistence::SerializedValue::Float(clamped),
        });
    }
}

/// Resolves UI-scaled logical drag displacement and logical track height (accounting for `HiDPI`,
/// [`UiScale`], and `ZoomableView` / [`UiTransform`] scaling) so pointer drags track 1:1 on screen.
fn resolve_fader_drag_metrics(
    node: &ComputedNode,
    ugt: Option<&UiGlobalTransform>,
    ui_scale_value: Option<f32>,
    raw_delta_y: f32,
) -> (f32, f32) {
    let safe_us = match ui_scale_value {
        Some(scale) if scale.is_finite() && scale > 1.0e-4 => scale,
        _ => 1.0,
    };
    let delta_ui = -raw_delta_y / safe_us;
    let physical_height = match ugt {
        Some(gt) => crate::touch::ui_transform_aabb_size(node.size(), gt).y,
        None => node.size().y,
    };
    if physical_height.is_finite() && physical_height > 0.0 {
        let logical_height = (physical_height * safe_inv_scale(node)).max(MIN_FADER_HEIGHT_PX);
        (delta_ui, logical_height)
    } else {
        (delta_ui, MIN_FADER_HEIGHT_PX)
    }
}

/// Sets up state persistence observers for the fader (load + save).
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
              mut query: Query<'_, '_, (&mut FaderState, &Children, Option<&mut A11yNode>)>,
              mut fills: Query<'_, '_, &mut Node, With<FaderFill>>,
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

                let percent = fader_fill_percent(state.as_ref());
                sync_fader_fill_children(children, percent, &mut fills);

                if let Some(sig) = bind_signal {
                    commands.set_signal(sig, v);
                }
            }
        },
    );

    let key_for_save = key;
    cmd.observe(
        move |_: On<'_, '_, PointerDrag>,
              query: Query<'_, '_, &FaderState>,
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

type FaderDragQuery<'a> = (
    &'a mut FaderState,
    &'a ComputedNode,
    Option<&'a UiGlobalTransform>,
    Option<&'a mut A11yNode>,
    &'a mut FaderMomentum,
    &'a Children,
);

/// Sets up the drag interaction observer for the fader.
fn setup_drag_observer(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    min: f32,
    max: f32,
    bind_signal: Option<Entity>,
) {
    cmd.observe(
        move |_: On<'_, '_, PointerDragStart>, mut commands: Commands<'_, '_>| {
            commands
                .entity(widget_entity)
                .insert(crate::widgets::UserManipulating);
        },
    );

    cmd.observe(
        move |_: On<'_, '_, PointerDragEnd>, mut commands: Commands<'_, '_>| {
            commands
                .entity(widget_entity)
                .try_remove::<crate::widgets::UserManipulating>();
        },
    );

    cmd.observe(
        move |mut trigger: On<'_, '_, PointerDrag>,
              mut query: Query<'_, '_, FaderDragQuery<'_>>,
              mut fills: Query<'_, '_, &mut Node, With<FaderFill>>,
              ui_scale: Option<Res<'_, UiScale>>,
              time: Res<'_, Time>,
              mut commands: Commands<'_, '_>| {
            if !trigger.delta.y.is_finite() {
                return;
            }
            trigger.propagate(false);
            let Ok((mut state, node, ugt, a11y_node, mut momentum, children)) =
                query.get_mut(widget_entity)
            else {
                return;
            };

            let (lo, hi) = ordered_bounds(min, max);
            let safe_cur = if state.as_ref().current.is_finite() {
                state.as_ref().current.clamp(lo, hi)
            } else {
                lo
            };
            let prev_vel = if momentum.as_ref().velocity.is_finite() {
                momentum.as_ref().velocity
            } else {
                0.0
            };

            let (delta_up_px, logical_height) = resolve_fader_drag_metrics(
                node,
                ugt,
                ui_scale.as_deref().map(|s| s.0),
                trigger.delta.y,
            );

            let range = hi - lo;
            let clamped = if range > f32::EPSILON {
                let raw_dt = time.delta_secs();
                let dt = if raw_dt.is_finite() {
                    raw_dt.max(MIN_DRAG_DT_SECS)
                } else {
                    MIN_DRAG_DT_SECS
                };
                let instant_vel = delta_up_px / dt;
                let next_vel = if instant_vel.is_finite() {
                    prev_vel * VELOCITY_EMA_PREV_WEIGHT + instant_vel * VELOCITY_EMA_NEW_WEIGHT
                } else {
                    prev_vel
                };
                if momentum.as_ref().velocity.to_bits() != next_vel.to_bits() {
                    momentum.velocity = next_vel;
                }
                (safe_cur + (delta_up_px / logical_height) * range).clamp(lo, hi)
            } else {
                if momentum.as_ref().velocity != 0.0 {
                    momentum.velocity = 0.0;
                }
                lo
            };
            if state.as_ref().current.to_bits() != clamped.to_bits() {
                state.current = clamped;
            }

            update_a11y_value_if_changed(a11y_node, clamped);

            let percent = fader_fill_percent(state.as_ref());
            sync_fader_fill_children(children, percent, &mut fills);

            if let Some(sig) = bind_signal {
                commands.set_signal(sig, clamped);
            }
        },
    );
}

fn resolve_fader_press_fraction(
    rel: Option<&RelativeCursorPosition>,
    pointer_pos: Vec2,
    ugt: Option<&UiGlobalTransform>,
    computed: Option<&ComputedNode>,
    ui_scale: Option<&UiScale>,
) -> Option<f32> {
    if let Some(norm) = rel.and_then(|r| r.normalized)
        && norm.y.is_finite()
    {
        return Some((HALF_SCALE - norm.y).clamp(0.0, 1.0));
    }
    let (Some(ugt), Some(computed)) = (ugt, computed) else {
        return None;
    };
    if !pointer_pos.y.is_finite() {
        return None;
    }
    let (tl, sz) = crate::touch::window_node_rect(computed, ugt, ui_scale)?;
    Some((1.0 - (pointer_pos.y - tl.y) / sz.y.max(f32::EPSILON)).clamp(0.0, 1.0))
}

type FaderPressQueryData<'a> = (
    &'a mut FaderState,
    &'a mut FaderMomentum,
    &'a mut DirectNumericEntry,
    &'a mut FaderLastClick,
    Option<&'a RelativeCursorPosition>,
    Option<&'a UiGlobalTransform>,
    Option<&'a ComputedNode>,
    Option<&'a mut A11yNode>,
    &'a Children,
);

/// Sets up press (focus, direct tap-to-value, double-tap numeric entry) and blur observers.
fn setup_press_and_blur_observers(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    min: f32,
    max: f32,
    bind_signal: Option<Entity>,
    state_key: Option<String>,
) {
    cmd.observe(
        move |mut trigger: On<'_, '_, PointerPress>,
              mut query: Query<'_, '_, FaderPressQueryData<'_>>,
              mut fills: Query<'_, '_, &mut Node, With<FaderFill>>,
              ui_scale: Option<Res<'_, UiScale>>,
              time: Option<Res<'_, Time>>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            if let Some(mut fm) = focus_manager {
                crate::focus::set_focus_from_pointer(&mut fm, &mut commands, widget_entity);
            }
            if trigger.button != PointerButton::Primary {
                return;
            }
            trigger.propagate(false);
            let Ok((
                mut state,
                mut momentum,
                mut entry,
                mut last_click,
                rel,
                ugt,
                computed,
                a11y_node,
                children,
            )) = query.get_mut(widget_entity)
            else {
                return;
            };

            let now = time
                .as_deref()
                .map(Time::elapsed_secs)
                .filter(|t| t.is_finite());
            if let Some(current_time) = now {
                if last_click
                    .as_ref()
                    .last_click
                    .is_some_and(|prev| current_time - prev <= FADER_DOUBLE_CLICK_WINDOW_SECS)
                {
                    last_click.last_click = None;
                    entry.original_value = state.as_ref().current;
                    entry.buffer.clear();
                    entry.active = true;
                    return;
                }
                last_click.last_click = Some(current_time);
            }

            if entry.as_ref().active {
                return;
            }

            let Some(fraction) = resolve_fader_press_fraction(
                rel,
                trigger.pointer.position,
                ugt,
                computed,
                ui_scale.as_deref(),
            ) else {
                return;
            };

            let (lo, hi) = ordered_bounds(min, max);
            let range = hi - lo;
            let clamped = if range > f32::EPSILON {
                (lo + fraction * range).clamp(lo, hi)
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

            let percent = fader_fill_percent(state.as_ref());
            sync_fader_fill_children(children, percent, &mut fills);

            if let Some(sig) = bind_signal {
                commands.set_signal(sig, clamped);
            }
            if let Some(ref key) = state_key {
                commands.trigger(crate::persistence::SaveStateKey {
                    key: key.clone(),
                    value: crate::persistence::SerializedValue::Float(clamped),
                });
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
}

/// Sets up the signal observer to sync fader state when the bound signal changes.
fn setup_signal_observer(cmd: &mut EntityCommands<'_>, sig: Entity, widget_entity: Entity) {
    cmd.commands().observe_signal_scoped(
        sig,
        widget_entity,
        move |trigger: On<'_, '_, OnChange<f32>>,
              mut query: Query<'_, '_, (&mut FaderState, &Children, Option<&mut A11yNode>)>,
              mut fills: Query<'_, '_, &mut Node, With<FaderFill>>| {
            if !trigger.new_value.is_finite() {
                return;
            }
            if let Ok((mut state, children, a11y_node)) = query.get_mut(widget_entity) {
                let next = trigger.new_value;
                if state.as_ref().current.to_bits() != next.to_bits() {
                    state.current = next;
                }
                update_a11y_value_if_changed(a11y_node, next);

                let percent = fader_fill_percent(state.as_ref());
                sync_fader_fill_children(children, percent, &mut fills);
            }
        },
    );
}

const FADER_LABEL_SLOT_WIDTH_PX: f32 = 80.0;

fn spawn_fader_label(fader: &mut ChildSpawnerCommands<'_>, label: String, on_surface: Color) {
    fader
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                bottom: Val::Px(FADER_LABEL_BOTTOM_OFFSET_PX - 6.0),
                width: Val::Px(FADER_LABEL_SLOT_WIDTH_PX),
                margin: UiRect::left(Val::Px(-FADER_LABEL_SLOT_WIDTH_PX * 0.5)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|slot| {
            slot.spawn((
                Text::new(label),
                TextFont {
                    font_size: FontSize::Px(FADER_LABEL_FONT_PX),
                    ..default()
                },
                TextColor(on_surface),
                ThemedColor::TextOnSurface,
                TextLayout::new(Justify::Center, LineBreak::NoWrap),
                Pickable::IGNORE,
            ));
        });
}

impl Widget for Fader {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let (lo, hi) = ordered_bounds(self.min, self.max);
        let initial = self
            .initial
            .filter(|v| v.is_finite())
            .unwrap_or(lo)
            .clamp(lo, hi);
        let initial_state = FaderState {
            min: lo,
            max: hi,
            current: initial,
        };
        let initial_percent = fader_fill_percent(&initial_state);

        let mut cmd = parent.spawn((
            Node::default(),
            Button,
            FocusPolicy::Block,
            UiTransform::IDENTITY,
            RelativeCursorPosition::default(),
            initial_state,
            FaderMomentum::default(),
            Interaction::None,
            crate::animations::InteractionSpring::subtle(),
        ));
        cmd.insert((
            FaderLastClick::default(),
            DirectNumericEntry::default(),
            next_auto_tab_index(),
            crate::touch::TouchTargetMinimum {
                pointer_min: Vec2::new(28.0, 64.0),
                touch_min: Vec2::new(vut_core::MIN_TOUCH_TARGET_PX, 84.0),
            },
        ));

        if let Some(sig) = self.bind {
            cmd.insert(FaderBindSignal(sig));
        }

        self.modifier.apply(&mut cmd);

        let theme = ThemeTokens::default();
        cmd.insert((
            ThemedColor::BackgroundSurfaceDim,
            BackgroundColor(theme.surface_dim),
            BorderColor::all(theme.outline),
            A11yNode::new(crate::accessibility::A11yRole::Slider)
                .label(self.label.clone())
                .value(format!("{initial:.1}"))
                .range(lo, hi, initial),
        ));

        let widget_entity = cmd.id();
        let bind_signal = self.bind;

        if let Some(key) = self.state_key.as_deref() {
            setup_state_persistence(&mut cmd, key, widget_entity, bind_signal);
        }

        cmd.with_children(|fader| {
            fader.spawn((
                Node {
                    width: Val::Percent(PERCENT_SCALE),
                    height: Val::Percent(initial_percent),
                    border_radius: BorderRadius::all(Val::Px(3.0)),
                    ..default()
                },
                BackgroundColor(theme.primary),
                ThemedColor::BackgroundPrimary,
                FaderFill,
            ));

            spawn_fader_label(fader, self.label.clone(), theme.on_surface);

            spawn_direct_entry_badge(fader);
        });

        setup_press_and_blur_observers(
            &mut cmd,
            widget_entity,
            lo,
            hi,
            bind_signal,
            self.state_key,
        );
        setup_drag_observer(&mut cmd, widget_entity, lo, hi, bind_signal);

        if let Some(sig) = bind_signal {
            setup_signal_observer(&mut cmd, sig, widget_entity);
        }

        widget_entity
    }
}

type FaderMomentumQueryData<'a> = (
    Entity,
    &'a mut FaderState,
    &'a mut FaderMomentum,
    &'a Interaction,
    Option<&'a FaderBindSignal>,
    &'a Children,
    Option<&'a crate::widgets::UserManipulating>,
    Option<&'a DirectNumericEntry>,
);

/// Applies bounded-`dt` momentum decay to faders with zero idle component mutations.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_fader_momentum(
    time: Res<'_, Time>,
    mut query: Query<'_, '_, FaderMomentumQueryData<'_>>,
    mut fills: Query<'_, '_, &mut Node, With<FaderFill>>,
    mut commands: Commands<'_, '_>,
) {
    let safe_dt = sanitize_momentum_dt(time.delta_secs());

    for (
        entity,
        mut state,
        mut momentum,
        interaction,
        bind_signal,
        children,
        user_manip,
        direct_entry,
    ) in &mut query
    {
        let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
        let cur = state.as_ref().current;
        if !cur.is_finite() {
            state.current = lo;
            if momentum.as_ref().velocity != 0.0 || !momentum.as_ref().velocity.is_finite() {
                momentum.velocity = 0.0;
            }
            continue;
        }

        let vel = momentum.as_ref().velocity;
        if !vel.is_finite() {
            momentum.velocity = 0.0;
            continue;
        }

        if *interaction == Interaction::Pressed
            || user_manip.is_some()
            || direct_entry.is_some_and(|e| e.active)
        {
            continue;
        }

        if vel.abs() > FADER_MOMENTUM_MIN_VELOCITY {
            let range = hi - lo;
            if range <= f32::EPSILON {
                momentum.velocity = 0.0;
                continue;
            }
            if safe_dt <= 0.0 {
                continue;
            }
            tracing::trace!("Applying fader momentum to {entity:?}: velocity={vel}");
            let delta = vel * safe_dt;
            let value_change = (delta / FADER_MOMENTUM_REFERENCE_PX) * range;

            let new_val = cur + value_change;
            let clamped = new_val.clamp(lo, hi);

            if (cur - clamped).abs() > FADER_VALUE_EPSILON {
                state.current = clamped;
                let percent = fader_fill_percent(state.as_ref());
                sync_fader_fill_children(children, percent, &mut fills);
                if let Some(sig) = bind_signal {
                    commands.set_signal(sig.0, clamped);
                }

                let hit_limit = (new_val - clamped).abs() > FADER_VALUE_EPSILON;
                let friction = if hit_limit {
                    FADER_FRICTION_AT_LIMIT
                } else {
                    FADER_FRICTION_FREE
                };
                let decayed = vel * friction.powf(safe_dt * REFERENCE_FRAME_RATE_HZ);
                momentum.velocity =
                    if !decayed.is_finite() || decayed.abs() < FADER_MOMENTUM_MIN_VELOCITY {
                        0.0
                    } else {
                        decayed
                    };
            } else {
                momentum.velocity = 0.0;
            }
        } else if vel != 0.0 {
            momentum.velocity = 0.0;
        }
    }
}

/// Smoothly interpolates `FaderFill` height toward `FaderState::current` using bounded-`dt`
/// exponential smoothing (`1.0 - (-rate * safe_dt).exp()`), producing zero mutations when settled.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_fader_animations(
    time: Res<'_, Time>,
    query: Query<'_, '_, (&FaderState, &Children)>,
    mut fills: Query<'_, '_, &mut Node, With<FaderFill>>,
) {
    let safe_dt = sanitize_momentum_dt(time.delta_secs());
    let alpha = 1.0 - (-FADER_ANIM_RATE * safe_dt).exp();

    for (state, children) in &query {
        let target_pct = fader_fill_percent(state);
        for child in children {
            let Ok(mut fill_node) = fills.get_mut(*child) else {
                continue;
            };
            let current_pct = match fill_node.as_ref().height {
                Val::Percent(p) if p.is_finite() => p,
                _ => {
                    fill_node.height = Val::Percent(target_pct);
                    continue;
                }
            };
            if current_pct.to_bits() == target_pct.to_bits() {
                continue;
            }
            let diff = target_pct - current_pct;
            if diff.abs() <= FADER_FILL_SNAP_PERCENT {
                fill_node.height = Val::Percent(target_pct);
                continue;
            }
            if safe_dt <= 0.0 {
                continue;
            }
            let interpolated = current_pct + diff * alpha;
            let next_pct = if !interpolated.is_finite()
                || (target_pct - interpolated).abs() <= FADER_FILL_SNAP_PERCENT
            {
                target_pct
            } else {
                interpolated.clamp(0.0, PERCENT_SCALE)
            };
            if next_pct.to_bits() != current_pct.to_bits() {
                fill_node.height = Val::Percent(next_pct);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use super::*;

    #[test]
    fn test_fader_hidpi_inverse_scale_factor_and_idle_guards() {
        let computed = ComputedNode {
            size: Vec2::new(40.0, 200.0),
            inverse_scale_factor: 0.5,
            ..Default::default()
        };
        // 1. 2x Retina HiDPI (`window_scale = 2.0`, `UiScale = 1.0`): 50 window-px drag = 50% of 100 dp fader.
        let (up_px, logical_h) = resolve_fader_drag_metrics(&computed, None, Some(1.0), -50.0);
        assert!((up_px - 50.0).abs() < f32::EPSILON);
        assert!((logical_h - 100.0).abs() < f32::EPSILON);

        // 2. 2x `UiScale` zoom (`window_scale = 1.0`, `UiScale = 2.0`): fader spans 200 window-px, so 50 window-px = 25%.
        let (up_zoomed, h_zoomed) = resolve_fader_drag_metrics(&computed, None, Some(2.0), -50.0);
        assert!((up_zoomed - 25.0).abs() < f32::EPSILON);
        assert!((h_zoomed - 100.0).abs() < f32::EPSILON);

        // 3. 2x `ZoomableView` `UiTransform` scale (`UiScale = 1.0`): effective track height doubles to 200 dp.
        let zoomed_gt = UiGlobalTransform::from(bevy::math::Affine2::from_scale_angle_translation(
            Vec2::splat(2.0),
            0.0,
            Vec2::ZERO,
        ));
        let (up_view, h_view) =
            resolve_fader_drag_metrics(&computed, Some(&zoomed_gt), Some(1.0), -50.0);
        assert!((up_view - 50.0).abs() < f32::EPSILON);
        assert!((h_view - 200.0).abs() < f32::EPSILON);

        let mut app = App::new();
        app.init_resource::<Time>();
        app.add_systems(Update, (update_fader_momentum, update_fader_animations));

        let fill = app
            .world_mut()
            .spawn((
                Node {
                    height: Val::Percent(50.0),
                    ..default()
                },
                FaderFill,
            ))
            .id();
        let fader = app
            .world_mut()
            .spawn((
                FaderState {
                    min: 0.0,
                    max: 1.0,
                    current: 0.5,
                },
                FaderMomentum::default(),
                Interaction::None,
            ))
            .add_child(fill)
            .id();

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.world_mut().clear_trackers();
        app.world_mut().run_schedule(Update);

        let fader_ref = app.world().entity(fader);
        assert!(!fader_ref.get_ref::<FaderState>().unwrap().is_changed());
        assert!(!fader_ref.get_ref::<FaderMomentum>().unwrap().is_changed());
        assert!(
            !app.world()
                .entity(fill)
                .get_ref::<Node>()
                .unwrap()
                .is_changed()
        );

        app.world_mut()
            .get_mut::<FaderMomentum>(fader)
            .unwrap()
            .velocity = 20.0;
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(500));
        app.world_mut().run_schedule(Update);

        let post = app.world().get::<FaderState>(fader).unwrap().current;
        assert!(
            (post - 0.51).abs() < 1e-4,
            "Expected bounded 0.05s momentum step to 0.51, got {post}"
        );
    }

    #[test]
    fn fader_bounds_handle_equal_and_inverted_ranges() {
        assert_eq!(ordered_bounds(1.0, 0.0), (0.0, 1.0));
        assert_eq!(ordered_bounds(5.0, 5.0), (5.0, 5.0));
        let degenerate = FaderState {
            min: 0.5,
            max: 0.5,
            current: 0.5,
        };
        assert_eq!(fader_fill_percent(&degenerate), 0.0);
    }
}
