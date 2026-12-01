use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
};

/// Direction of the divider line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DividerDirection {
    /// A horizontal line spanning the full width of the parent.
    Horizontal,
    /// A vertical line spanning the full height of the parent.
    Vertical,
}

/// A thin line separator for visually dividing content.
///
/// Similar to HTML's `<hr>` element or Flutter's `Divider` widget.
/// Can be oriented either horizontally (default) or vertically.
///
/// # Example
///
/// ```
/// use vut::widgets::divider::Divider;
///
/// let divider = Divider::new().thickness(2.0).vertical();
/// ```
#[derive(Debug)]
pub struct Divider {
    /// The modifier controlling additional layout properties.
    pub modifier: Modifier,
    /// Thickness of the divider line in pixels.
    pub thickness: f32,
    /// Color of the divider line.
    pub color: ThemedColor,
    /// Direction of the divider: horizontal or vertical.
    pub direction: DividerDirection,
}

impl Divider {
    /// Creates a new horizontal `Divider` with default styling.
    ///
    /// Defaults to 1px thickness, `InsetGrey` color, horizontal direction.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
            thickness: 1.0,
            color: ThemedColor::BorderOutlineVariant,
            direction: DividerDirection::Horizontal,
        }
    }

    /// Sets the thickness of the divider in pixels.
    #[must_use]
    pub const fn thickness(mut self, thickness: f32) -> Self {
        self.thickness = thickness;
        self
    }

    /// Sets the color of the divider.
    #[must_use]
    pub const fn color(mut self, color: ThemedColor) -> Self {
        self.color = color;
        self
    }

    /// Sets the direction to vertical.
    #[must_use]
    pub const fn vertical(mut self) -> Self {
        self.direction = DividerDirection::Vertical;
        self
    }

    /// Sets the direction to horizontal.
    #[must_use]
    pub const fn horizontal(mut self) -> Self {
        self.direction = DividerDirection::Horizontal;
        self
    }

    /// Sets the direction of the divider.
    #[must_use]
    pub const fn direction(mut self, direction: DividerDirection) -> Self {
        self.direction = direction;
        self
    }
}

impl HasModifier for Divider {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for Divider {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let node = match self.direction {
            DividerDirection::Horizontal => Node {
                width: Val::Percent(100.0),
                height: Val::Px(self.thickness),
                margin: UiRect::axes(Val::ZERO, Val::Px(4.0)),
                ..default()
            },
            DividerDirection::Vertical => Node {
                width: Val::Px(self.thickness),
                height: Val::Percent(100.0),
                margin: UiRect::axes(Val::Px(4.0), Val::ZERO),
                ..default()
            },
        };

        let mut cmd = parent.spawn(node);
        if self.color == ThemedColor::BorderOutlineVariant {
            cmd.insert(crate::theme::ThemedStyle {
                surface: Some(crate::theme::SurfaceRole::ContainerHigh),
                force_borderless: true,
                ..default()
            });
        } else {
            cmd.insert((
                BackgroundColor(ThemeTokens::default().resolve(&self.color)),
                self.color,
            ));
        }

        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}

impl Default for Divider {
    fn default() -> Self {
        Self::new()
    }
}
