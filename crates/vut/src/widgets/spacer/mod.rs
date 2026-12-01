use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::Widget,
};

/// An invisible widget that expands to fill available space along the flex axis.
///
/// Flexible expanding space widget for row and column flex layouts.
/// When placed inside a `Row` or `Column`, it pushes siblings apart by consuming
/// all remaining flexible space.
///
/// # Example
///
/// ```
/// use vut::widgets::spacer::Spacer;
///
/// let spacer = Spacer::new().min_size(8.0);
/// ```
#[derive(Debug)]
pub struct Spacer {
    /// The modifier controlling additional layout properties.
    pub modifier: Modifier,
    /// Minimum size in the flex direction, in pixels. Defaults to 0.
    pub min_size: f32,
}

impl Spacer {
    /// Creates a new `Spacer` with no minimum size.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
            min_size: 0.0,
        }
    }

    /// Sets the minimum size of the spacer in the flex direction (pixels).
    ///
    /// This ensures the spacer takes at least this much space even when
    /// other flex items are competing for room.
    #[must_use]
    pub const fn min_size(mut self, size: f32) -> Self {
        self.min_size = size;
        self
    }
}

impl HasModifier for Spacer {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for Spacer {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let min = self.min_size;

        let mut cmd = parent.spawn((Node {
            flex_grow: 1.0,
            flex_shrink: 0.0,
            min_width: Val::Px(min),
            min_height: Val::Px(min),
            ..default()
        },));

        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}

impl Default for Spacer {
    fn default() -> Self {
        Self::new()
    }
}
