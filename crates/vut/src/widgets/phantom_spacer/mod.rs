use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{
    animations::{AnimationProperty, AnimationTrack, AnimationTracks, EaseCurve},
    drag_drop::DespawnAfterAnimation,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::Widget,
};

/// A spacer that animates its size from 0 to target (growing) or target to 0 (shrinking).
///
/// Used for structural layout animations (Phantom Spacers).
#[derive(Debug)]
pub struct PhantomSpacer {
    /// The modifier controlling additional layout properties.
    pub modifier: Modifier,
    /// The target size in pixels.
    pub size: f32,
    /// The duration of the animation in seconds.
    pub duration: f32,
    /// The property to animate (Width or Height).
    pub property: AnimationProperty,
    /// Whether the spacer is growing from 0 to size, or shrinking from size to 0.
    pub growing: bool,
}

impl PhantomSpacer {
    /// Creates a new `PhantomSpacer`.
    #[must_use]
    pub const fn new(property: AnimationProperty, size: f32, duration: f32, growing: bool) -> Self {
        Self {
            modifier: Modifier::new(),
            size,
            duration,
            property,
            growing,
        }
    }
}

impl HasModifier for PhantomSpacer {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for PhantomSpacer {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let (start, target) = if self.growing {
            (0.0, self.size)
        } else {
            (self.size, 0.0)
        };

        let mut node = Node::default();

        match self.property {
            AnimationProperty::Width => node.width = Val::Px(start),
            AnimationProperty::Height => node.height = Val::Px(start),
            _ => {
                // Default to width if unsupported property is passed
                node.width = Val::Px(start);
            }
        }

        let mut cmd = parent.spawn(node);

        let track = AnimationTrack::new(
            self.property,
            start,
            target,
            self.duration,
            EaseCurve::CubicOut,
        );

        cmd.insert(AnimationTracks::new(track));

        if !self.growing {
            cmd.insert(DespawnAfterAnimation);
        }

        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}
