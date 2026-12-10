use bevy::{
    ecs::{hierarchy::ChildSpawnerCommands, system::SystemParam},
    prelude::*,
};
use bevy_picking::prelude::PointerClick;

use crate::{
    Button, Interaction,
    environment::VutEnvironment,
    focus::{FocusManager, next_auto_tab_index, set_focus_from_pointer},
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
};

/// State component tracking the on/off state of the toggle switch.
#[derive(Component, Debug)]
pub struct ToggleSwitchState {
    /// Whether the toggle is currently in the "on" position.
    pub is_on: bool,
}

/// Component storing the bound `Signal<bool>` entity for a [`ToggleSwitch`].
#[derive(Component, Debug, Clone, Copy)]
pub struct ToggleBindSignal(pub Entity);

/// Marker component for the sliding thumb element.
#[derive(Component, Debug)]
pub struct ToggleSwitchThumb;

/// Marker component for the toggle track (pill-shaped background).
#[derive(Component, Debug)]
pub struct ToggleSwitchTrack;

/// Tactile animated pill toggle switch with keyboard, touch, and AccessKit support.
///
/// Renders a rounded pill background (gray when off, accent color when on) with
/// a circular thumb that slides between left and right positions. Clicking
/// toggles the state. Optionally binds to a `Signal<bool>` for two-way reactive updates.
///
/// # Example
///
/// ```
/// use vut::widgets::toggle_switch::ToggleSwitch;
///
/// let toggle = ToggleSwitch::new("Dark Mode").start_on(true);
/// ```
#[derive(Debug)]
pub struct ToggleSwitch {
    /// The modifier controlling additional layout properties.
    pub modifier: Modifier,
    /// Label text displayed next to the toggle.
    pub label: String,
    /// Optional `Signal<bool>` entity for two-way binding.
    pub bind: Option<Entity>,
    /// Optional state persistence key.
    pub state_key: Option<String>,
    /// Whether the toggle starts in the "on" position.
    pub start_on: bool,
    /// When `true`, expands to `100%` width with the label left-aligned and the switch right-aligned
    /// (`JustifyContent::SpaceBetween`), ideal for settings cards and mobile lists.
    pub full_width: bool,
}

/// Width of the toggle track in pixels.
const TRACK_WIDTH: f32 = 44.0;
/// Height of the toggle track in pixels.
const TRACK_HEIGHT: f32 = 24.0;
/// Diameter of the thumb circle in pixels.
const THUMB_SIZE: f32 = 20.0;
/// Padding inside the track around the thumb.
const TRACK_PADDING: f32 = 2.0;
/// Minimum horizontal swipe delta (`px`) to flip a toggle switch via touch/pointer drag.
const TOGGLE_SWIPE_THRESHOLD_PX: f32 = 10.0;

impl ToggleSwitch {
    /// Creates a new `ToggleSwitch` with the given label, starting in the off position.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        let label_str: String = label.into();
        Self {
            modifier: Modifier::new()
                .a11y_role(crate::accessibility::A11yRole::Switch)
                .a11y_label(label_str.clone()),
            label: label_str,
            bind: None,
            state_key: None,
            start_on: false,
            full_width: false,
        }
    }

    /// Sets whether the toggle starts in the "on" position.
    #[must_use]
    pub const fn start_on(mut self, on: bool) -> Self {
        self.start_on = on;
        self
    }

    /// Spans the row across `100%` width with label on the start edge and toggle pill right-aligned.
    #[must_use]
    pub const fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    /// Binds this toggle to a `Signal<bool>` entity for two-way reactive updates.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }

    /// Sets the state persistence key for saving/restoring toggle state.
    #[must_use]
    pub fn state_key(mut self, key: impl Into<String>) -> Self {
        self.state_key = Some(key.into());
        self
    }
}

impl HasModifier for ToggleSwitch {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Computes the thumb's GPU X translation offset (`0.0` off .. `20.0` on; zero Taffy relayout).
const fn thumb_offset_x(is_on: bool) -> f32 {
    if is_on {
        TRACK_WIDTH - THUMB_SIZE - TRACK_PADDING * 2.0
    } else {
        0.0
    }
}

/// Returns the track background color for the given state.
const fn track_color(is_on: bool) -> ThemedColor {
    if is_on {
        ThemedColor::BackgroundPrimary
    } else {
        ThemedColor::BackgroundSurfaceContainerHigh
    }
}

fn attach_toggle_activate_and_persistence_observers(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    bind_signal: Option<Entity>,
    state_key: Option<&str>,
) {
    let save_key_for_activate = state_key.map(str::to_owned);
    cmd.observe(
        move |_: On<'_, '_, crate::focus::FocusActivate>,
              mut query: Query<
            '_,
            '_,
            (
                &mut ToggleSwitchState,
                Option<&mut crate::accessibility::A11yNode>,
            ),
        >,
              track_q: Query<'_, '_, &Children>,
              mut bg_q: ToggleTrackQuery<'_, '_>,
              mut thumb_q: Query<
            '_,
            '_,
            &mut crate::animations::SpringTransform,
            With<ToggleSwitchThumb>,
        >,
              theme: Option<Res<'_, ThemeTokens>>,
              mut haptics: Option<MessageWriter<'_, crate::touch::HapticRequest>>,
              mut commands: Commands<'_, '_>| {
            if let Ok((mut state, mut a11y)) = query.get_mut(widget_entity) {
                state.is_on = !state.is_on;
                let next = state.is_on;
                sync_toggle_a11y(a11y.as_mut(), next);
                let fallback = ThemeTokens::default();
                let tok = theme.as_deref().unwrap_or(&fallback);
                sync_toggle_visuals(widget_entity, next, &track_q, &mut bg_q, &mut thumb_q, tok);
                if let Some(ref mut hw) = haptics {
                    hw.write(crate::touch::HapticRequest(
                        vut_core::HapticEvent::LightImpact,
                    ));
                }
                if let Some(sig) = bind_signal {
                    commands.set_signal(sig, next);
                }
                if let Some(ref key) = save_key_for_activate {
                    commands.trigger(crate::persistence::SaveStateKey {
                        key: key.clone(),
                        value: crate::persistence::SerializedValue::Bool(next),
                    });
                }
            }
        },
    );

    if let Some(key) = state_key.map(str::to_owned) {
        cmd.insert(crate::persistence::StateKey(key.clone()));
        cmd.observe(
            move |trigger: On<'_, '_, crate::persistence::PushStateKey>,
                  mut query: Query<
                '_,
                '_,
                (
                    &mut ToggleSwitchState,
                    Option<&mut crate::accessibility::A11yNode>,
                ),
            >,
                  track_q: Query<'_, '_, &Children>,
                  mut bg_q: ToggleTrackQuery<'_, '_>,
                  mut thumb_q: Query<
                '_,
                '_,
                &mut crate::animations::SpringTransform,
                With<ToggleSwitchThumb>,
            >,
                  theme: Res<'_, ThemeTokens>,
                  mut commands: Commands<'_, '_>| {
                if trigger.key != key {
                    return;
                }
                if let Ok((mut state, mut a11y)) = query.get_mut(widget_entity)
                    && let crate::persistence::SerializedValue::Bool(v) = trigger.value
                {
                    state.is_on = v;
                    sync_toggle_a11y(a11y.as_mut(), v);
                    sync_toggle_visuals(
                        widget_entity,
                        v,
                        &track_q,
                        &mut bg_q,
                        &mut thumb_q,
                        &theme,
                    );
                    if let Some(sig) = bind_signal {
                        commands.set_signal(sig, v);
                    }
                }
            },
        );
    }
}

fn spawn_toggle_children(container: &mut ChildSpawnerCommands<'_>, label: &str, is_on: bool) {
    if !label.is_empty() {
        container.spawn((
            Text::new(label.to_owned()),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(ThemeTokens::default().on_surface),
            ThemedColor::TextOnSurface,
        ));
    }

    let init_track_col = ThemeTokens::default().resolve(&track_color(is_on));
    let init_x = thumb_offset_x(is_on);
    let mut init_thumb_spring =
        crate::animations::SpringTransform::settled(vut_core::SpringSpec::SNAPPY);
    init_thumb_spring.tx = vut_core::SpringState::settled(init_x);

    container
        .spawn((
            Node {
                width: Val::Px(TRACK_WIDTH),
                height: Val::Px(TRACK_HEIGHT),
                border_radius: BorderRadius::all(Val::Px(TRACK_HEIGHT / 2.0)),
                ..default()
            },
            BackgroundColor(init_track_col),
            crate::animations::SpringColor::background(
                init_track_col,
                vut_core::SpringSpec::SNAPPY,
            ),
            track_color(is_on),
            ToggleSwitchTrack,
            Button,
            Interaction::default(),
            UiTransform::IDENTITY,
            crate::animations::InteractionSpring::subtle(),
        ))
        .with_children(|track| {
            track.spawn((
                Node {
                    width: Val::Px(THUMB_SIZE),
                    height: Val::Px(THUMB_SIZE),
                    position_type: PositionType::Absolute,
                    top: Val::Px(TRACK_PADDING),
                    left: Val::Px(TRACK_PADDING),
                    border_radius: BorderRadius::all(Val::Px(THUMB_SIZE / 2.0)),
                    ..default()
                },
                init_thumb_spring,
                UiTransform::from_translation(Val2::px(init_x, 0.0)),
                BackgroundColor(ThemeTokens::default().surface),
                ThemedColor::BackgroundSurface,
                ToggleSwitchThumb,
            ));
        });
}

fn attach_toggle_pointer_observers(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    bind_signal: Option<Entity>,
    state_key: Option<String>,
) {
    cmd.observe(
        move |mut trigger: On<'_, '_, PointerPress>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            trigger.propagate(false);
            if let Some(mut fm) = focus_manager {
                set_focus_from_pointer(&mut fm, &mut commands, widget_entity);
            }
        },
    );

    let save_key_for_drag = state_key.clone();
    cmd.observe(
        move |mut trigger: On<'_, '_, PointerDrag>,
              mut state_q: Query<
            '_,
            '_,
            (
                &mut ToggleSwitchState,
                Option<&mut crate::accessibility::A11yNode>,
            ),
        >,
              children_q: Query<'_, '_, &Children>,
              mut bg_q: ToggleTrackQuery<'_, '_>,
              mut thumb_q: Query<
            '_,
            '_,
            &mut crate::animations::SpringTransform,
            With<ToggleSwitchThumb>,
        >,
              theme: Option<Res<'_, ThemeTokens>>,
              mut haptics: Option<MessageWriter<'_, crate::touch::HapticRequest>>,
              mut commands: Commands<'_, '_>| {
            let delta = trigger.delta;
            if !delta.x.is_finite()
                || !delta.y.is_finite()
                || delta.x.abs() < TOGGLE_SWIPE_THRESHOLD_PX
                || delta.x.abs() <= delta.y.abs()
            {
                return;
            }
            trigger.propagate(false);
            let desired = delta.x > 0.0;
            if let Ok((mut state, mut a11y)) = state_q.get_mut(widget_entity)
                && state.as_ref().is_on != desired
            {
                state.is_on = desired;
                sync_toggle_a11y(a11y.as_mut(), desired);
                let default_theme = ThemeTokens::default();
                let theme_ref = theme.as_deref().unwrap_or(&default_theme);
                sync_toggle_visuals(
                    widget_entity,
                    desired,
                    &children_q,
                    &mut bg_q,
                    &mut thumb_q,
                    theme_ref,
                );
                if let Some(ref mut hw) = haptics {
                    hw.write(crate::touch::HapticRequest(
                        vut_core::HapticEvent::LightImpact,
                    ));
                }
                if let Some(sig) = bind_signal {
                    commands.set_signal(sig, desired);
                }
                if let Some(ref key) = save_key_for_drag {
                    commands.trigger(crate::persistence::SaveStateKey {
                        key: key.clone(),
                        value: crate::persistence::SerializedValue::Bool(desired),
                    });
                }
            }
        },
    );

    cmd.observe(
        move |mut trigger: On<'_, '_, PointerClick>,
              mut state_q: Query<
            '_,
            '_,
            (
                &mut ToggleSwitchState,
                Option<&mut crate::accessibility::A11yNode>,
            ),
        >,
              children_q: Query<'_, '_, &Children>,
              mut bg_q: ToggleTrackQuery<'_, '_>,
              mut thumb_q: Query<
            '_,
            '_,
            &mut crate::animations::SpringTransform,
            With<ToggleSwitchThumb>,
        >,
              theme: Option<Res<'_, ThemeTokens>>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut haptics: Option<MessageWriter<'_, crate::touch::HapticRequest>>,
              mut commands: Commands<'_, '_>| {
            if crate::touch::should_suppress_touch_click(
                trigger.pointer.id,
                trigger.entity,
                arena.as_deref(),
            ) {
                return;
            }
            trigger.propagate(false);
            if let Some(mut fm) = focus_manager {
                set_focus_from_pointer(&mut fm, &mut commands, widget_entity);
            }
            if let Ok((mut state, mut a11y)) = state_q.get_mut(widget_entity) {
                state.is_on = !state.is_on;
                let new_on = state.is_on;
                sync_toggle_a11y(a11y.as_mut(), new_on);
                let default_theme = ThemeTokens::default();
                let theme_ref = theme.as_deref().unwrap_or(&default_theme);

                sync_toggle_visuals(
                    widget_entity,
                    new_on,
                    &children_q,
                    &mut bg_q,
                    &mut thumb_q,
                    theme_ref,
                );
                if let Some(ref mut hw) = haptics {
                    hw.write(crate::touch::HapticRequest(
                        vut_core::HapticEvent::LightImpact,
                    ));
                }

                if let Some(sig) = bind_signal {
                    commands.set_signal(sig, new_on);
                }
            }
        },
    );

    if let Some(key) = state_key {
        cmd.observe(
            move |trigger: On<'_, '_, PointerClick>,
                  arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
                  query: Query<'_, '_, &ToggleSwitchState>,
                  mut commands: Commands<'_, '_>| {
                if crate::touch::should_suppress_touch_click(
                    trigger.pointer.id,
                    trigger.entity,
                    arena.as_deref(),
                ) {
                    return;
                }
                if let Ok(state) = query.get(widget_entity) {
                    commands.trigger(crate::persistence::SaveStateKey {
                        key: key.clone(),
                        value: crate::persistence::SerializedValue::Bool(state.is_on),
                    });
                }
            },
        );
    }
}

fn attach_toggle_signal_observer(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    bind_signal: Entity,
) {
    cmd.commands().observe_signal_scoped(
        bind_signal,
        widget_entity,
        move |trigger: On<'_, '_, OnChange<bool>>,
              mut state_q: Query<
            '_,
            '_,
            (
                &mut ToggleSwitchState,
                Option<&mut crate::accessibility::A11yNode>,
            ),
        >,
              children_q: Query<'_, '_, &Children>,
              mut bg_q: ToggleTrackQuery<'_, '_>,
              mut thumb_q: Query<
            '_,
            '_,
            &mut crate::animations::SpringTransform,
            With<ToggleSwitchThumb>,
        >,
              theme: Res<'_, ThemeTokens>| {
            if let Ok((mut state, mut a11y)) = state_q.get_mut(widget_entity) {
                let new_on = trigger.new_value;
                state.is_on = new_on;
                sync_toggle_a11y(a11y.as_mut(), new_on);
                sync_toggle_visuals(
                    widget_entity,
                    new_on,
                    &children_q,
                    &mut bg_q,
                    &mut thumb_q,
                    &theme,
                );
            }
        },
    );
}

impl Widget for ToggleSwitch {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let bind_signal = self.bind;
        let is_on = self.start_on;

        // Outer container: row with label + track
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                width: if self.full_width {
                    Val::Percent(100.0)
                } else {
                    Val::Auto
                },
                justify_content: if self.full_width {
                    JustifyContent::SpaceBetween
                } else {
                    JustifyContent::FlexStart
                },
                align_items: AlignItems::Center,
                min_height: Val::Px(TRACK_HEIGHT),
                column_gap: Val::Px(8.0),
                ..default()
            },
            ToggleSwitchState { is_on },
            crate::touch::TouchTargetMinimum {
                pointer_min: Vec2::new(40.0, TRACK_HEIGHT),
                touch_min: Vec2::splat(vut_core::MIN_TOUCH_TARGET_PX),
            },
            bevy::window::CursorIcon::System(bevy::window::SystemCursorIcon::Pointer),
            next_auto_tab_index(),
            Interaction::None,
        ));
        if let Some(sig) = bind_signal {
            cmd.insert(ToggleBindSignal(sig));
        }

        self.modifier.apply(&mut cmd);
        cmd.insert(
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Switch)
                .label(self.label.clone())
                .toggled(if is_on {
                    crate::accessibility::A11yToggled::True
                } else {
                    crate::accessibility::A11yToggled::False
                }),
        );
        let widget_entity = cmd.id();

        attach_toggle_activate_and_persistence_observers(
            &mut cmd,
            widget_entity,
            bind_signal,
            self.state_key.as_deref(),
        );
        cmd.with_children(|container| {
            spawn_toggle_children(container, &self.label, is_on);
        });
        attach_toggle_pointer_observers(&mut cmd, widget_entity, bind_signal, self.state_key);
        if let Some(sig) = bind_signal {
            attach_toggle_signal_observer(&mut cmd, widget_entity, sig);
        }

        widget_entity
    }
}

type ToggleTrackQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut BackgroundColor,
        &'static mut ThemedColor,
        Option<&'static mut crate::animations::SpringColor>,
    ),
    With<ToggleSwitchTrack>,
>;

/// Synchronizes the toggle switch via 4-lane SIMD `OKLab` track color + GPU `UiTransform` thumb spring
/// (zero Taffy layout reflow).
pub(crate) fn sync_toggle_visuals(
    widget_entity: Entity,
    is_on: bool,
    children_q: &Query<'_, '_, &Children>,
    bg_q: &mut ToggleTrackQuery<'_, '_>,
    thumb_q: &mut Query<'_, '_, &mut crate::animations::SpringTransform, With<ToggleSwitchThumb>>,
    theme: &ThemeTokens,
) {
    if let Ok(children) = children_q.get(widget_entity) {
        let new_token = track_color(is_on);
        let next_bg = theme.resolve(&new_token);
        let next_x = thumb_offset_x(is_on);
        for child in children {
            if let Ok((mut bg, mut tc, sc_opt)) = bg_q.get_mut(*child) {
                if *tc.as_ref() != new_token {
                    *tc = new_token.clone();
                }
                if let Some(mut sc) = sc_opt {
                    let cur_bg = bg.as_ref().0;
                    if sc.as_ref().is_settled() {
                        sc.snap(cur_bg);
                    }
                    sc.retarget(next_bg);
                } else if bg.as_ref().0 != next_bg {
                    bg.0 = next_bg;
                }

                if let Ok(track_children) = children_q.get(*child) {
                    for thumb_ent in track_children {
                        if let Ok(mut thumb_sp) = thumb_q.get_mut(*thumb_ent) {
                            thumb_sp.tx.retarget(next_x);
                        }
                    }
                }
            }
        }
    }
}

#[inline]
fn sync_toggle_a11y(a11y: Option<&mut Mut<'_, crate::accessibility::A11yNode>>, is_on: bool) {
    if let Some(node) = a11y {
        let next = Some(if is_on {
            crate::accessibility::A11yToggled::True
        } else {
            crate::accessibility::A11yToggled::False
        });
        if node.as_ref().toggled != next {
            node.toggled = next;
        }
    }
}

type ToggleKbStateQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ToggleSwitchState,
        Option<&'static mut crate::accessibility::A11yNode>,
        Option<&'static ToggleBindSignal>,
        Option<&'static crate::persistence::StateKey>,
    ),
>;

/// System parameters for keyboard activation of [`ToggleSwitch`] widgets.
#[derive(SystemParam)]
pub struct ToggleSwitchKbParams<'w, 's> {
    states: ToggleKbStateQuery<'w, 's>,
    children: Query<'w, 's, &'static Children>,
    tracks: ToggleTrackQuery<'w, 's>,
    thumbs: Query<'w, 's, &'static mut crate::animations::SpringTransform, With<ToggleSwitchThumb>>,
}

impl core::fmt::Debug for ToggleSwitchKbParams<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ToggleSwitchKbParams")
            .finish_non_exhaustive()
    }
}

impl ToggleSwitchKbParams<'_, '_> {
    /// Toggles `focused` if it is a [`ToggleSwitch`], syncing visuals, AccessKit toggled state,
    /// signal, and persistence.
    pub(crate) fn activate_focused(
        &mut self,
        focused: Entity,
        theme: &ThemeTokens,
        commands: &mut Commands<'_, '_>,
    ) -> bool {
        let Ok((mut state, mut a11y, bind_sig, state_key)) = self.states.get_mut(focused) else {
            return false;
        };
        let next_on = !state.as_ref().is_on;
        state.is_on = next_on;
        sync_toggle_a11y(a11y.as_mut(), next_on);
        sync_toggle_visuals(
            focused,
            next_on,
            &self.children,
            &mut self.tracks,
            &mut self.thumbs,
            theme,
        );
        if let Some(sig) = bind_sig {
            commands.set_signal(sig.0, next_on);
        }
        if let Some(key) = state_key {
            commands.trigger(crate::persistence::SaveStateKey {
                key: key.0.clone(),
                value: crate::persistence::SerializedValue::Bool(next_on),
            });
        }
        true
    }
}
