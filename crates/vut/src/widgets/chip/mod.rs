use alloc::borrow::Cow;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{
    Button,
    environment::VutEnvironment,
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
};

/// State component tracking the selected/dismissed state of a chip.
#[derive(Component, Debug)]
pub struct ChipState {
    /// Whether this chip is currently selected.
    pub selected: bool,
}

/// Marker component for the dismiss ("×") button inside a chip.
#[derive(Component, Debug)]
pub struct ChipDismissButton;

/// A compact element for labels, tags, or filter selections.
///
/// Compact pill tokens suitable for input tags, filter toggles, and status pills,
/// filter selections, or action triggers. Supports a selected state
/// and an optional dismiss button.
///
/// # Example
///
/// ```
/// use vut::widgets::chip::Chip;
///
/// let chip = Chip::new("Rust").selected(true).dismissible(true);
/// ```
#[derive(Debug)]
pub struct Chip {
    /// The modifier controlling additional layout properties.
    pub modifier: Modifier,
    /// The label text displayed on the chip (borrows static literals with zero heap allocation).
    pub label: Cow<'static, str>,
    /// Whether the chip shows a dismiss ("×") button.
    pub dismissible: bool,
    /// Whether the chip starts in the selected state.
    pub selected: bool,
    /// Optional `Signal<bool>` entity for the selected state.
    pub bind: Option<Entity>,
}

impl Chip {
    /// Creates a new `Chip` with the given label text.
    #[must_use]
    pub fn new(label: impl Into<Cow<'static, str>>) -> Self {
        Self {
            modifier: Modifier::new(),
            label: label.into(),
            dismissible: false,
            selected: false,
            bind: None,
        }
    }

    /// Sets whether the chip starts in the selected state.
    #[must_use]
    pub const fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Sets whether the chip shows a dismiss button.
    #[must_use]
    pub const fn dismissible(mut self, dismissible: bool) -> Self {
        self.dismissible = dismissible;
        self
    }

    /// Binds this chip to a `Signal<bool>` for the selected state.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }
}

impl HasModifier for Chip {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Returns background color based on selected state.
const fn chip_bg(selected: bool) -> ThemedColor {
    if selected {
        ThemedColor::BackgroundPrimary
    } else {
        ThemedColor::BackgroundSurfaceContainerHigh
    }
}

/// Returns text color based on selected state.
const fn chip_text_color(selected: bool) -> ThemedColor {
    if selected {
        ThemedColor::TextOnPrimary
    } else {
        ThemedColor::TextOnSurface
    }
}

fn apply_chip_selection(
    sel: bool,
    bg: &mut BackgroundColor,
    tc: &mut ThemedColor,
    children: &Children,
    text_q: &mut Query<'_, '_, (&mut TextColor, &mut ThemedColor), Without<ChipState>>,
    theme: &ThemeTokens,
) {
    let new_bg = chip_bg(sel);
    *tc = new_bg.clone();
    bg.0 = theme.resolve(&new_bg);

    for child in children {
        if let Ok((mut child_tc, mut child_themed)) = text_q.get_mut(*child) {
            let new_text_c = chip_text_color(sel);
            *child_themed = new_text_c.clone();
            child_tc.0 = theme.resolve(&new_text_c);
        }
    }
}

type ChipToggleQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ChipState,
        &'static mut BackgroundColor,
        &'static mut ThemedColor,
        Option<&'static mut crate::accessibility::A11yNode>,
        &'static Children,
    ),
>;

fn toggle_chip_entity(
    widget_entity: Entity,
    bind_signal: Option<Entity>,
    state_q: &mut ChipToggleQuery<'_, '_>,
    text_q: &mut Query<'_, '_, (&mut TextColor, &mut ThemedColor), Without<ChipState>>,
    theme: &ThemeTokens,
    commands: &mut Commands<'_, '_>,
) {
    match state_q.get_mut(widget_entity) {
        Ok((mut state, mut bg, mut tc, a11y_opt, children)) => {
            state.selected = !state.selected;
            let sel = state.selected;
            if let Some(mut a11y) = a11y_opt {
                a11y.is_selected = sel;
                a11y.toggled = Some(if sel {
                    crate::accessibility::A11yToggled::True
                } else {
                    crate::accessibility::A11yToggled::False
                });
            }
            apply_chip_selection(sel, &mut bg, &mut tc, children, text_q, theme);
            if let Some(sig) = bind_signal {
                commands.set_signal(sig, sel);
            }
        }
        Err(err) => {
            tracing::trace!("Chip {widget_entity:?} toggle query miss: {err}");
        }
    }
}

fn attach_chip_observers(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    bind_signal: Option<Entity>,
) {
    // Toggle selected on pointer click (`:focus-visible` suppressed until keyboard use)
    cmd.observe(
        move |mut trigger: On<'_, '_, PointerClick>,
              mut state_q: ChipToggleQuery<'_, '_>,
              mut text_q: Query<'_, '_, (&mut TextColor, &mut ThemedColor), Without<ChipState>>,
              focus_mgr: Option<ResMut<'_, crate::focus::FocusManager>>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              theme: Res<'_, ThemeTokens>,
              mut commands: Commands<'_, '_>| {
            if crate::touch::should_suppress_touch_click(
                trigger.pointer.id,
                trigger.entity,
                arena.as_deref(),
            ) {
                return;
            }
            trigger.propagate(false);
            if let Some(mut fm) = focus_mgr {
                crate::focus::set_focus_from_pointer(&mut fm, &mut commands, widget_entity);
            }
            toggle_chip_entity(
                widget_entity,
                bind_signal,
                &mut state_q,
                &mut text_q,
                &theme,
                &mut commands,
            );
        },
    );

    // Toggle selected on keyboard Space/Enter or gamepad South (`FocusActivate`)
    cmd.observe(
        move |_: On<'_, '_, crate::focus::FocusActivate>,
              mut state_q: ChipToggleQuery<'_, '_>,
              mut text_q: Query<'_, '_, (&mut TextColor, &mut ThemedColor), Without<ChipState>>,
              theme: Res<'_, ThemeTokens>,
              mut commands: Commands<'_, '_>| {
            toggle_chip_entity(
                widget_entity,
                bind_signal,
                &mut state_q,
                &mut text_q,
                &theme,
                &mut commands,
            );
        },
    );

    // Observe bound Signal<bool>
    if let Some(sig) = bind_signal {
        cmd.commands().observe_signal_scoped(
            sig,
            widget_entity,
            move |trigger: On<'_, '_, OnChange<bool>>,
                  mut state_q: Query<
                '_,
                '_,
                (
                    &mut ChipState,
                    &mut BackgroundColor,
                    &mut ThemedColor,
                    &Children,
                ),
            >,
                  mut text_q: Query<
                '_,
                '_,
                (&mut TextColor, &mut ThemedColor),
                Without<ChipState>,
            >,
                  theme: Res<'_, ThemeTokens>| {
                match state_q.get_mut(widget_entity) {
                    Ok((mut state, mut bg, mut tc, children)) => {
                        let sel = trigger.new_value;
                        state.selected = sel;
                        apply_chip_selection(sel, &mut bg, &mut tc, children, &mut text_q, &theme);
                    }
                    Err(err) => {
                        tracing::debug!("Skipping chip signal sync after despawn: {err}");
                    }
                }
            },
        );
    }
}

impl Widget for Chip {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let bind_signal = self.bind;
        let is_selected = self.selected;

        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                column_gap: Val::Px(4.0),
                border_radius: BorderRadius::all(Val::Px(12.0)),
                ..default()
            },
            BackgroundColor(ThemeTokens::default().resolve(&chip_bg(is_selected))),
            chip_bg(is_selected),
            ChipState {
                selected: is_selected,
            },
            Button,
            crate::touch::TouchTargetMinimum {
                pointer_min: Vec2::new(36.0, 26.0),
                touch_min: Vec2::splat(vut_core::MIN_TOUCH_TARGET_PX),
            },
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::ToggleButton)
                .label(self.label.as_ref())
                .selected(is_selected)
                .toggled(if is_selected {
                    crate::accessibility::A11yToggled::True
                } else {
                    crate::accessibility::A11yToggled::False
                }),
            crate::focus::next_auto_tab_index(),
            bevy::window::CursorIcon::System(bevy::window::SystemCursorIcon::Pointer),
        ));

        self.modifier.apply(&mut cmd);
        let widget_entity = cmd.id();

        cmd.with_children(|chip| {
            // Label text
            chip.spawn((
                Text::new(self.label.into_owned()),
                TextFont {
                    font_size: FontSize::Px(11.0),
                    ..default()
                },
                TextColor(ThemeTokens::default().resolve(&chip_text_color(is_selected))),
                chip_text_color(is_selected),
                Pickable::IGNORE,
            ));

            // Dismiss button
            if self.dismissible {
                chip.spawn((
                    Text::new("×"),
                    TextFont {
                        font_size: FontSize::Px(12.0),
                        ..default()
                    },
                    TextColor(ThemeTokens::default().resolve(&chip_text_color(is_selected))),
                    chip_text_color(is_selected),
                    ChipDismissButton,
                    Button,
                ));
            }
        });

        attach_chip_observers(&mut cmd, widget_entity, bind_signal);

        widget_entity
    }
}
