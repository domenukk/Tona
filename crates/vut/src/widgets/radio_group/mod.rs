use bevy::{
    ecs::{hierarchy::ChildSpawnerCommands, system::SystemParam},
    prelude::*,
};

use crate::{
    Button,
    accessibility::A11yNode,
    environment::VutEnvironment,
    focus::{FocusManager, next_auto_tab_index},
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::TactilePalette,
    widget::Widget,
};

/// State for a radio group widget.
#[derive(Component, Debug)]
pub struct RadioGroupState {
    /// Index of the currently selected option.
    pub selected_index: usize,
    /// Total number of options in the group.
    pub num_options: usize,
}

/// Component storing the bound `Signal<usize>` entity for a [`RadioGroup`].
#[derive(Component, Debug, Clone, Copy)]
pub struct RadioGroupBindSignal(pub Entity);

/// Marker component for radio buttons within a group.
#[derive(Component, Debug)]
pub struct RadioButtonMarker {
    /// Index of this button within the group.
    pub index: usize,
}

/// Synchronizes the visual selection state of all radio option buttons in a [`RadioGroup`].
pub(crate) fn sync_radio_group_visuals(
    selected_index: usize,
    group_children: &Children,
    children_query: &Query<'_, '_, &Children>,
    node_query: &mut Query<'_, '_, (&mut BackgroundColor, &mut A11yNode), With<RadioButtonMarker>>,
    text_query: &mut Query<'_, '_, &mut TextColor>,
) {
    let Some(&row_entity) = group_children.get(1) else {
        return;
    };
    let Ok(buttons) = children_query.get(row_entity) else {
        return;
    };
    for (i, btn_entity) in buttons.iter().enumerate() {
        let is_selected = i == selected_index;
        if let Ok((mut bg, mut a11y)) = node_query.get_mut(btn_entity) {
            let next_bg = if is_selected {
                Color::from(TactilePalette::ChassisDark)
            } else {
                Color::from(TactilePalette::Transparent)
            };
            if bg.as_ref().0 != next_bg {
                bg.0 = next_bg;
            }
            if a11y.as_ref().is_selected != is_selected {
                a11y.is_selected = is_selected;
            }
        }
        if let Ok(btn_children) = children_query.get(btn_entity)
            && let Some(&text_entity) = btn_children.first()
            && let Ok(mut text_color) = text_query.get_mut(text_entity)
        {
            let next_text = if is_selected {
                Color::from(TactilePalette::SafetyCyan)
            } else {
                Color::from(TactilePalette::ChassisDark)
            };
            if text_color.as_ref().0 != next_text {
                text_color.0 = next_text;
            }
        }
    }
}

/// A widget that displays a group of radio buttons.
#[derive(Debug)]
pub struct RadioGroup {
    /// Label for the group.
    pub label: String,
    /// List of option labels.
    pub options: Vec<String>,
    /// Initial selected index.
    pub start_index: usize,
    /// Optional entity to bind the selected index to via signals.
    pub bind: Option<Entity>,
    /// Optional key for persisting the state.
    pub state_key: Option<String>,
    /// Style modifier for the radio group.
    pub modifier: Modifier,
}

impl RadioGroup {
    /// Creates a new `RadioGroup` with the given label and options.
    pub fn new(label: impl Into<String>, options: &[&str]) -> Self {
        Self {
            label: label.into(),
            options: options.iter().map(|&s| s.to_owned()).collect(),
            start_index: 0,
            bind: None,
            state_key: None,
            modifier: Modifier::new().column().margin(UiRect::all(Val::Px(4.0))),
        }
    }

    /// Sets the state key for persistence.
    #[must_use]
    pub fn state_key(mut self, key: impl Into<String>) -> Self {
        self.state_key = Some(key.into());
        self
    }

    /// Sets the initial selected index.
    #[must_use]
    pub const fn start_index(mut self, index: usize) -> Self {
        self.start_index = index;
        self
    }

    /// Binds the selected index to a signal.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }
}

impl HasModifier for RadioGroup {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

struct RadioOptionSpec<'a> {
    widget_entity: Entity,
    option: &'a str,
    index: usize,
    is_last: bool,
    is_selected: bool,
    bind_signal: Option<Entity>,
    state_key: Option<&'a str>,
}

fn attach_radio_group_observers(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    bind_signal: Option<Entity>,
    state_key: Option<&str>,
) {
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

    if let Some(key) = state_key.map(str::to_owned) {
        cmd.insert(crate::persistence::StateKey(key.clone()));
        cmd.observe(
            move |trigger: On<'_, '_, crate::persistence::PushStateKey>,
                  mut query: Query<'_, '_, (&mut RadioGroupState, &Children)>,
                  children_query: Query<'_, '_, &Children>,
                  mut node_query: Query<
                '_,
                '_,
                (&mut BackgroundColor, &mut A11yNode),
                With<RadioButtonMarker>,
            >,
                  mut text_query: Query<'_, '_, &mut TextColor>,
                  mut commands: Commands<'_, '_>| {
                if trigger.key != key {
                    return;
                }
                if let Ok((mut state, group_children)) = query.get_mut(widget_entity)
                    && let crate::persistence::SerializedValue::Usize(v) = trigger.value
                {
                    state.selected_index = v;
                    sync_radio_group_visuals(
                        v,
                        group_children,
                        &children_query,
                        &mut node_query,
                        &mut text_query,
                    );

                    if let Some(sig) = bind_signal {
                        commands.set_signal(sig, v);
                    }
                }
            },
        );
    }

    if let Some(sig) = bind_signal {
        cmd.commands().observe_signal_scoped(
            sig,
            widget_entity,
            move |trigger: On<'_, '_, OnChange<usize>>,
                  mut query: Query<'_, '_, (&mut RadioGroupState, &Children)>,
                  children_query: Query<'_, '_, &Children>,
                  mut node_query: Query<
                '_,
                '_,
                (&mut BackgroundColor, &mut A11yNode),
                With<RadioButtonMarker>,
            >,
                  mut text_query: Query<'_, '_, &mut TextColor>| {
                if let Ok((mut state, group_children)) = query.get_mut(widget_entity) {
                    let new_index = trigger.new_value;
                    if state.as_ref().selected_index != new_index {
                        state.selected_index = new_index;
                    }
                    sync_radio_group_visuals(
                        new_index,
                        group_children,
                        &children_query,
                        &mut node_query,
                        &mut text_query,
                    );
                }
            },
        );
    }
}

fn attach_radio_button_click_observer(
    btn_cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    index: usize,
    bind_signal: Option<Entity>,
    click_state_key: Option<String>,
) {
    btn_cmd.observe(
        move |mut trigger: On<'_, '_, PointerClick>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut state_query: Query<'_, '_, (&mut RadioGroupState, &Children)>,
              children_query: Query<'_, '_, &Children>,
              mut node_query: Query<
            '_,
            '_,
            (&mut BackgroundColor, &mut A11yNode),
            With<RadioButtonMarker>,
        >,
              mut text_query: Query<'_, '_, &mut TextColor>,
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
            match state_query.get_mut(widget_entity) {
                Ok((mut state, group_children)) if state.as_ref().selected_index != index => {
                    state.selected_index = index;
                    sync_radio_group_visuals(
                        index,
                        group_children,
                        &children_query,
                        &mut node_query,
                        &mut text_query,
                    );
                    if let Some(sig) = bind_signal {
                        commands.set_signal(sig, index);
                    }
                    if let Some(ref key) = click_state_key {
                        commands.trigger(crate::persistence::SaveStateKey {
                            key: key.clone(),
                            value: crate::persistence::SerializedValue::Usize(index),
                        });
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::trace!("RadioGroup {widget_entity:?} click query miss: {err}");
                }
            }
        },
    );
}

fn spawn_radio_option_button(
    row: &mut ChildSpawnerCommands<'_>,
    spec: &RadioOptionSpec<'_>,
    theme_def: &crate::theme::ThemeTokens,
) {
    let bg_col = if spec.is_selected {
        theme_def.primary
    } else {
        Color::NONE
    };
    let text_col = if spec.is_selected {
        theme_def.on_primary
    } else {
        theme_def.on_surface
    };

    let mut btn_cmd = row.spawn((
        Node::default(),
        RadioButtonMarker { index: spec.index },
        Button,
        crate::touch::TouchTargetMinimum {
            pointer_min: Vec2::new(36.0, 28.0),
            touch_min: Vec2::splat(vut_core::MIN_TOUCH_TARGET_PX),
        },
        bevy::window::CursorIcon::System(bevy::window::SystemCursorIcon::Pointer),
        A11yNode::new(crate::accessibility::A11yRole::RadioButton)
            .label(spec.option.to_owned())
            .selected(spec.is_selected)
            .toggled(if spec.is_selected {
                crate::accessibility::A11yToggled::True
            } else {
                crate::accessibility::A11yToggled::False
            }),
    ));
    btn_cmd
        .insert(Node {
            padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
            border: if spec.is_last {
                UiRect::all(Val::Px(0.0))
            } else {
                UiRect::right(Val::Px(1.0))
            },
            ..default()
        })
        .insert(crate::theme::ThemedColor::BorderOutline)
        .insert(BorderColor::all(theme_def.outline))
        .insert(BackgroundColor(bg_col));
    if spec.is_selected {
        btn_cmd.insert(crate::theme::ThemedColor::BackgroundPrimary);
    }

    attach_radio_button_click_observer(
        &mut btn_cmd,
        spec.widget_entity,
        spec.index,
        spec.bind_signal,
        spec.state_key.map(str::to_owned),
    );
    let option_label = spec.option.to_owned();
    let is_selected = spec.is_selected;
    btn_cmd.with_children(|btn| {
        btn.spawn((
            Text::new(option_label),
            TextFont {
                font_size: FontSize::Px(11.0),
                ..default()
            },
            if is_selected {
                crate::theme::ThemedColor::TextOnPrimary
            } else {
                crate::theme::ThemedColor::TextOnSurface
            },
            TextColor(text_col),
        ));
    });
}

impl Widget for RadioGroup {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let num_options = self.options.len();
        let start_index = self.start_index;
        let bind_signal = self.bind;

        let mut cmd = parent.spawn((
            Node::default(),
            RadioGroupState {
                selected_index: start_index,
                num_options,
            },
            next_auto_tab_index(),
        ));
        if let Some(sig) = bind_signal {
            cmd.insert(RadioGroupBindSignal(sig));
        }

        self.modifier.apply(&mut cmd);
        cmd.insert(
            A11yNode::new(crate::accessibility::A11yRole::RadioGroup).label(self.label.clone()),
        );

        let widget_entity = cmd.id();
        attach_radio_group_observers(
            &mut cmd,
            widget_entity,
            bind_signal,
            self.state_key.as_deref(),
        );

        cmd.with_children(|container| {
            // High density Label
            container.spawn((
                Text::new(self.label.clone()),
                TextFont {
                    font_size: FontSize::Px(11.0),
                    ..default()
                },
                crate::theme::ThemedColor::TextOnSurfaceVariant,
                TextColor(crate::theme::ThemeTokens::default().on_surface_variant),
            ));

            // Container for buttons (compact intrinsic width, zero right-side slack)
            container
                .spawn((Node::default(),))
                .insert(Node {
                    flex_direction: FlexDirection::Row,
                    align_self: AlignSelf::FlexStart,
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(6.0)),
                    overflow: Overflow::clip(),
                    ..default()
                })
                .insert(crate::theme::ThemedColor::BorderOutline)
                .insert(BorderColor::all(
                    crate::theme::ThemeTokens::default().outline,
                ))
                .with_children(|row| {
                    let theme_def = crate::theme::ThemeTokens::default();
                    for (i, option) in self.options.iter().enumerate() {
                        let spec = RadioOptionSpec {
                            widget_entity,
                            option,
                            index: i,
                            is_last: i + 1 == num_options,
                            is_selected: i == start_index,
                            bind_signal,
                            state_key: self.state_key.as_deref(),
                        };
                        spawn_radio_option_button(row, &spec, &theme_def);
                    }
                });
        });

        widget_entity
    }
}

type RadioGroupKbStateQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut RadioGroupState,
        Option<&'static Children>,
        Option<&'static RadioGroupBindSignal>,
        Option<&'static crate::persistence::StateKey>,
    ),
>;

/// System parameters for keyboard navigation of [`RadioGroup`] widgets.
#[derive(SystemParam)]
pub struct RadioGroupKbParams<'w, 's> {
    states: RadioGroupKbStateQuery<'w, 's>,
    children: Query<'w, 's, &'static Children>,
    buttons: Query<
        'w,
        's,
        (&'static mut BackgroundColor, &'static mut A11yNode),
        With<RadioButtonMarker>,
    >,
    texts: Query<'w, 's, &'static mut TextColor>,
}

impl core::fmt::Debug for RadioGroupKbParams<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RadioGroupKbParams").finish_non_exhaustive()
    }
}

impl RadioGroupKbParams<'_, '_> {
    /// Navigates selection on `focused` if it is a [`RadioGroup`], syncing visuals, signal,
    /// and persistence.
    pub(crate) fn navigate_focused(
        &mut self,
        focused: Entity,
        select_fn: impl FnOnce(usize, usize) -> Option<usize>,
        commands: &mut Commands<'_, '_>,
    ) -> bool {
        let Ok((mut state, group_children_opt, bind_sig, state_key)) = self.states.get_mut(focused)
        else {
            return false;
        };
        if let Some(next_idx) = select_fn(state.as_ref().selected_index, state.as_ref().num_options)
        {
            state.selected_index = next_idx;
            if let Some(group_children) = group_children_opt {
                sync_radio_group_visuals(
                    next_idx,
                    group_children,
                    &self.children,
                    &mut self.buttons,
                    &mut self.texts,
                );
            }
            if let Some(sig) = bind_sig {
                commands.set_signal(sig.0, next_idx);
            }
            if let Some(key) = state_key {
                commands.trigger(crate::persistence::SaveStateKey {
                    key: key.0.clone(),
                    value: crate::persistence::SerializedValue::Usize(next_idx),
                });
            }
        }
        true
    }
}
