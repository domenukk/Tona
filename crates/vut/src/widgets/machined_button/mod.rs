use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_picking::prelude::PointerClick;

use crate::{
    Button, Interaction,
    environment::VutEnvironment,
    focus::{FocusManager, next_auto_tab_index},
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{TactilePalette, ThemeTokens, ThemedColor},
    widget::Widget,
};

/// State component for the `MachinedButton` widget.
#[derive(Component, Debug)]
pub struct MachinedButtonState {
    /// Whether the button is currently on (active).
    pub is_on: bool,
}

/// Component storing the bound `Signal<bool>` entity for a [`MachinedButton`].
#[derive(Component, Debug, Clone, Copy)]
pub struct MachinedButtonBindSignal(pub Entity);

/// Marker component for the text inside `MachinedButton`.
#[derive(Component, Debug)]
pub struct MachinedButtonText;

/// Synchronizes background, theme token, and label color for a [`MachinedButton`].
pub(crate) fn sync_machined_button_visuals(
    widget_entity: Entity,
    is_on: bool,
    mut bg: Mut<'_, BackgroundColor>,
    text_query: &mut Query<'_, '_, (&mut TextColor, &ChildOf), With<MachinedButtonText>>,
    theme: &ThemeTokens,
    commands: &mut Commands<'_, '_>,
) {
    let token = if is_on {
        ThemedColor::BackgroundPrimary
    } else {
        ThemedColor::BackgroundSurfaceDim
    };
    let next_bg = theme.resolve(&token);
    if bg.as_ref().0 != next_bg {
        bg.0 = next_bg;
    }
    commands.entity(widget_entity).insert(token);

    let next_text = if is_on {
        theme.on_primary
    } else {
        theme.on_surface
    };
    for (mut text_color, parent) in text_query.iter_mut() {
        if parent.0 == widget_entity && text_color.as_ref().0 != next_text {
            text_color.0 = next_text;
        }
    }
}

/// A toggle button with a "machined" or physical appearance.
#[derive(Debug)]
pub struct MachinedButton {
    /// The label text displayed on the button.
    pub label: String,
    /// Whether the button starts in the on state.
    pub start_on: bool,
    /// The signal entity to bind to for state updates.
    pub bind: Option<Entity>,
    /// The key used for state persistence.
    pub state_key: Option<String>,
    /// Style modifier for the widget.
    pub modifier: Modifier,
}

impl MachinedButton {
    /// Creates a new `MachinedButton` with the given label.
    pub fn new(label: impl Into<String>) -> Self {
        let label_str: String = label.into();
        Self {
            label: label_str.clone(),
            start_on: false,
            bind: None,
            state_key: None,
            modifier: Modifier::new()
                .size(Val::Px(40.0), Val::Px(20.0))
                .center()
                .margin(UiRect::all(Val::Px(5.0)))
                .bg_theme(TactilePalette::InsetGrey)
                .a11y_role(crate::accessibility::A11yRole::Button)
                .a11y_label(label_str),
        }
    }

    /// Sets whether the button starts in the on state.
    #[must_use]
    pub const fn start_on(mut self, on: bool) -> Self {
        self.start_on = on;
        self
    }

    /// Sets the key for state persistence.
    #[must_use]
    pub fn state_key(mut self, key: impl Into<String>) -> Self {
        self.state_key = Some(key.into());
        self
    }

    /// Binds the button to a boolean signal.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }
}

impl HasModifier for MachinedButton {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn toggle_machined_button(
    widget_entity: Entity,
    bind_signal: Option<Entity>,
    query: &mut Query<'_, '_, (&mut MachinedButtonState, Option<&mut BackgroundColor>)>,
    text_query: &mut Query<'_, '_, (&mut TextColor, &ChildOf), With<MachinedButtonText>>,
    theme: Option<&ThemeTokens>,
    commands: &mut Commands<'_, '_>,
) {
    if let Ok((mut state, bg_opt)) = query.get_mut(widget_entity) {
        state.is_on = !state.is_on;
        let is_on = state.is_on;
        if let Some(bg) = bg_opt {
            let default_theme = ThemeTokens::default();
            let theme_ref = theme.unwrap_or(&default_theme);
            sync_machined_button_visuals(widget_entity, is_on, bg, text_query, theme_ref, commands);
        }
        if let Some(sig) = bind_signal {
            commands.set_signal(sig, is_on);
        }
    }
}

fn attach_machined_button_persistence_load(
    cmd: &mut EntityCommands<'_>,
    key: String,
    widget_entity: Entity,
    bind_signal: Option<Entity>,
) {
    cmd.insert(crate::persistence::StateKey(key.clone()));
    cmd.observe(
        move |trigger: On<'_, '_, crate::persistence::PushStateKey>,
              mut query: Query<'_, '_, (&mut MachinedButtonState, &mut BackgroundColor)>,
              mut text_query: Query<
            '_,
            '_,
            (&mut TextColor, &ChildOf),
            With<MachinedButtonText>,
        >,
              theme: Res<'_, ThemeTokens>,
              mut commands: Commands<'_, '_>| {
            if trigger.key != key {
                return;
            }
            if let Ok((mut state, bg)) = query.get_mut(widget_entity)
                && let crate::persistence::SerializedValue::Bool(v) = trigger.value
            {
                state.is_on = v;
                sync_machined_button_visuals(
                    widget_entity,
                    v,
                    bg,
                    &mut text_query,
                    &theme,
                    &mut commands,
                );

                if let Some(sig) = bind_signal {
                    commands.set_signal(sig, v);
                }
            }
        },
    );
}

fn attach_machined_button_interaction_observers(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    bind_signal: Option<Entity>,
) {
    // Focus on press (pointer-originated so `:focus-visible` stays suppressed until keyboard use)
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

    // 1b. Observe Gamepad / Programmatic FocusActivate
    cmd.observe(
        move |_: On<'_, '_, crate::focus::FocusActivate>,
              mut query: Query<
            '_,
            '_,
            (&mut MachinedButtonState, Option<&mut BackgroundColor>),
        >,
              mut text_query: Query<
            '_,
            '_,
            (&mut TextColor, &ChildOf),
            With<MachinedButtonText>,
        >,
              theme: Option<Res<'_, ThemeTokens>>,
              mut commands: Commands<'_, '_>| {
            toggle_machined_button(
                widget_entity,
                bind_signal,
                &mut query,
                &mut text_query,
                theme.as_deref(),
                &mut commands,
            );
        },
    );

    // 1. Observe UI Click
    cmd.observe(
        move |mut trigger: On<'_, '_, PointerClick>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut query: Query<
            '_,
            '_,
            (&mut MachinedButtonState, Option<&mut BackgroundColor>),
        >,
              mut text_query: Query<
            '_,
            '_,
            (&mut TextColor, &ChildOf),
            With<MachinedButtonText>,
        >,
              theme: Option<Res<'_, ThemeTokens>>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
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
                crate::focus::set_focus_from_pointer(&mut fm, &mut commands, widget_entity);
            }
            toggle_machined_button(
                widget_entity,
                bind_signal,
                &mut query,
                &mut text_query,
                theme.as_deref(),
                &mut commands,
            );
        },
    );
}

fn attach_machined_button_persistence_save(
    cmd: &mut EntityCommands<'_>,
    key: String,
    widget_entity: Entity,
) {
    cmd.observe(
        move |trigger: On<'_, '_, PointerClick>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              query: Query<'_, '_, &MachinedButtonState>,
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

fn attach_machined_button_signal_observer(
    cmd: &mut EntityCommands<'_>,
    sig: Entity,
    widget_entity: Entity,
) {
    cmd.commands().observe_signal_scoped(
        sig,
        widget_entity,
        move |trigger: On<'_, '_, OnChange<bool>>,
              mut query: Query<'_, '_, (&mut MachinedButtonState, &mut BackgroundColor)>,
              mut text_query: Query<
            '_,
            '_,
            (&mut TextColor, &ChildOf),
            With<MachinedButtonText>,
        >,
              theme: Res<'_, ThemeTokens>,
              mut commands: Commands<'_, '_>| {
            if let Ok((mut state, bg)) = query.get_mut(widget_entity) {
                let is_on = trigger.new_value;
                state.is_on = is_on;
                sync_machined_button_visuals(
                    widget_entity,
                    is_on,
                    bg,
                    &mut text_query,
                    &theme,
                    &mut commands,
                );
            }
        },
    );
}

impl Widget for MachinedButton {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let token = if self.start_on {
            ThemedColor::BackgroundPrimary
        } else {
            ThemedColor::BackgroundSurfaceDim
        };

        let mut cmd = parent.spawn((
            Node::default(),
            Button,
            MachinedButtonState {
                is_on: self.start_on,
            },
            crate::touch::TouchTargetMinimum {
                pointer_min: Vec2::new(36.0, 28.0),
                touch_min: Vec2::splat(vut_core::MIN_TOUCH_TARGET_PX),
            },
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::ToggleButton)
                .label(self.label.clone())
                .toggled(if self.start_on {
                    crate::accessibility::A11yToggled::True
                } else {
                    crate::accessibility::A11yToggled::False
                }),
            next_auto_tab_index(),
            Interaction::default(),
            crate::animations::InteractionSpring::default(),
            token.clone(),
            crate::animations::AnimationTracks::default(),
        ));
        if let Some(sig) = self.bind {
            cmd.insert(MachinedButtonBindSignal(sig));
        }

        let initial_color = ThemeTokens::default().resolve(&token);
        let final_modifier = self.modifier.clone().bg(initial_color);
        final_modifier.apply(&mut cmd);

        let widget_entity = cmd.id();
        let bind_signal = self.bind;

        if let Some(key) = self.state_key.clone() {
            attach_machined_button_persistence_load(&mut cmd, key, widget_entity, bind_signal);
        }

        attach_machined_button_interaction_observers(&mut cmd, widget_entity, bind_signal);

        if let Some(key) = self.state_key {
            attach_machined_button_persistence_save(&mut cmd, key, widget_entity);
        }

        // 2. Observe bound Signal changes natively
        if let Some(sig) = bind_signal {
            attach_machined_button_signal_observer(&mut cmd, sig, widget_entity);
        }

        // Set visual text
        cmd.with_children(|p| {
            p.spawn((
                Text::new(self.label.clone()),
                TextFont {
                    font_size: FontSize::Px(12.0),
                    ..default()
                },
                TextColor(ThemeTokens::default().on_surface),
                ThemedColor::TextOnSurface,
                MachinedButtonText,
            ));
        });

        widget_entity
    }
}

type MachinedButtonKbStateQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut MachinedButtonState,
        Option<&'static mut BackgroundColor>,
        Option<&'static MachinedButtonBindSignal>,
        Option<&'static crate::persistence::StateKey>,
    ),
>;

/// System parameters for keyboard activation of [`MachinedButton`] widgets.
#[derive(SystemParam)]
pub struct MachinedButtonKbParams<'w, 's> {
    states: MachinedButtonKbStateQuery<'w, 's>,
    texts: Query<'w, 's, (&'static mut TextColor, &'static ChildOf), With<MachinedButtonText>>,
}

impl core::fmt::Debug for MachinedButtonKbParams<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MachinedButtonKbParams")
            .finish_non_exhaustive()
    }
}

impl MachinedButtonKbParams<'_, '_> {
    /// Toggles `focused` if it is a [`MachinedButton`], syncing visuals, signal, and persistence.
    pub(crate) fn activate_focused(
        &mut self,
        focused: Entity,
        theme: &ThemeTokens,
        commands: &mut Commands<'_, '_>,
    ) -> bool {
        let Ok((mut state, bg_opt, bind_sig, state_key)) = self.states.get_mut(focused) else {
            return false;
        };
        let next_on = !state.as_ref().is_on;
        state.is_on = next_on;
        if let Some(bg) = bg_opt {
            sync_machined_button_visuals(focused, next_on, bg, &mut self.texts, theme, commands);
        }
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
