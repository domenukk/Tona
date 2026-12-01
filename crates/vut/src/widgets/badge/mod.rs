use alloc::borrow::Cow;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{
    environment::VutEnvironment,
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
};

/// A small badge overlay that wraps any widget, displaying a notification
/// count or label in a colored circle positioned at the top-right corner.
///
/// Compact numeric count or presence indicator overlay anchored to a host widget.
///
/// # Example
///
/// ```
/// use vut::{builder::Label, theme::ThemedColor, widgets::badge::Badge};
///
/// let badge = Badge::new(Label::new("!"), "3").bg_color(ThemedColor::BackgroundError);
/// ```
#[derive(Debug)]
pub struct Badge<W: Widget> {
    /// The inner widget to display the badge on.
    pub widget: W,
    /// The text to display inside the badge (borrows static literals with zero heap allocation).
    pub label: Cow<'static, str>,
    /// The background color token for the badge.
    pub bg_color: ThemedColor,
    /// The text color token for the badge.
    pub tx_color: ThemedColor,
}

/// Marker component for the badge overlay element.
#[derive(Component, Debug)]
pub struct BadgeOverlay;

impl<W: Widget> Badge<W> {
    /// Creates a new `Badge` wrapping the given widget with the specified label.
    #[must_use]
    pub fn new(widget: W, label: impl Into<Cow<'static, str>>) -> Self {
        Self {
            widget,
            label: label.into(),
            bg_color: ThemedColor::BackgroundError,
            tx_color: ThemedColor::TextOnError,
        }
    }

    /// Sets the badge background color token.
    #[must_use]
    pub const fn bg_color(mut self, color: ThemedColor) -> Self {
        self.bg_color = color;
        self
    }

    /// Sets the badge text color token.
    #[must_use]
    pub const fn tx_color(mut self, color: ThemedColor) -> Self {
        self.tx_color = color;
        self
    }
}

impl<W: Widget> Widget for Badge<W> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let bg_token = self.bg_color.clone();
        let bg_color = ThemeTokens::default().resolve(&self.bg_color);
        let tx_token = self.tx_color.clone();
        let tx_color = ThemeTokens::default().resolve(&self.tx_color);
        let badge_label = self.label;

        let mut cmd = parent.spawn((Node::default(),));

        cmd.with_children(|wrapper| {
            self.widget.spawn(wrapper, env);

            wrapper
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(-4.0),
                        right: Val::Px(-4.0),
                        min_width: Val::Px(18.0),
                        height: Val::Px(18.0),
                        padding: UiRect::axes(Val::Px(4.0), Val::Px(0.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border_radius: BorderRadius::all(Val::Px(9.0)),
                        ..default()
                    },
                    BackgroundColor(bg_color),
                    bg_token,
                    BadgeOverlay,
                ))
                .with_children(|badge| {
                    badge.spawn((
                        Text::new(badge_label.into_owned()),
                        TextFont {
                            font_size: FontSize::Px(10.0),
                            ..default()
                        },
                        TextColor(tx_color),
                        tx_token,
                    ));
                });
        });

        cmd.id()
    }
}
