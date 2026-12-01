use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::Widget,
};

/// Controls how the image is scaled to fit within its container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFit {
    /// Scale the image to fit entirely within the container while maintaining
    /// aspect ratio. May leave empty space (letterboxing).
    Contain,
    /// Scale the image to cover the entire container while maintaining
    /// aspect ratio. May crop the image.
    Cover,
    /// Stretch the image to fill the container exactly, ignoring aspect ratio.
    Fill,
    /// Like `Contain`, but never scales the image larger than its natural size.
    ScaleDown,
}

/// An image widget that displays a Bevy `Handle<Image>`.
///
/// Provides multiple fit modes similar to CSS `object-fit` for controlling
/// how the image scales within its container bounds.
///
/// # Example
///
/// ```no_run
/// use bevy::prelude::*;
/// use vut::widgets::image_widget::{ImageFit, ImageWidget};
///
/// # let my_image_handle: Handle<Image> = Handle::default();
/// let img = ImageWidget::new(my_image_handle).fit(ImageFit::Cover);
/// ```
#[derive(Debug)]
pub struct ImageWidget {
    /// The modifier controlling size, padding, margin, and other layout properties.
    pub modifier: Modifier,
    /// The Bevy image handle to display.
    pub image: Handle<Image>,
    /// How the image should be scaled within its container.
    pub fit: ImageFit,
}

impl ImageWidget {
    /// Creates a new `ImageWidget` displaying the given image handle.
    ///
    /// Defaults to `ImageFit::Contain`.
    #[must_use]
    pub const fn new(image: Handle<Image>) -> Self {
        Self {
            modifier: Modifier::new(),
            image,
            fit: ImageFit::Contain,
        }
    }

    /// Sets the image fit mode.
    #[must_use]
    pub const fn fit(mut self, fit: ImageFit) -> Self {
        self.fit = fit;
        self
    }
}

impl HasModifier for ImageWidget {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for ImageWidget {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        // Outer container that clips overflow for Cover mode
        let mut cmd = parent.spawn((Node {
            overflow: Overflow::clip(),
            ..default()
        },));

        self.modifier.apply(&mut cmd);

        // Inner image node
        let image_node = match self.fit {
            ImageFit::Contain | ImageFit::Fill => Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            ImageFit::Cover => Node {
                // Cover: fill the container, overflow is clipped by parent
                min_width: Val::Percent(100.0),
                min_height: Val::Percent(100.0),
                ..default()
            },
            ImageFit::ScaleDown => Node {
                max_width: Val::Percent(100.0),
                max_height: Val::Percent(100.0),
                ..default()
            },
        };

        cmd.with_children(|container| {
            container.spawn((image_node, ImageNode::new(self.image)));
        });

        cmd.id()
    }
}
