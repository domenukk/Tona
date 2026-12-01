use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::{Widget, WidgetTuple},
};

/// Dock area state component.
#[derive(Component, Debug)]
#[require(crate::bounds::CachedLogicalBounds)]
pub struct DockAreaState;

/// Dock area component.
pub struct DockArea<C: WidgetTuple = ()> {
    /// State key.
    pub state_key: Option<String>,
    /// Modifier.
    pub modifier: Modifier,
    /// Children.
    pub children: C,
}

impl DockArea<()> {
    /// Creates a new instance.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state_key: None,
            modifier: Modifier::new()
                .size(Val::Percent(100.0), Val::Percent(100.0))
                .column(),
            children: (),
        }
    }
}

impl Default for DockArea<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: WidgetTuple> DockArea<C> {
    /// Children.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> DockArea<C2> {
        DockArea {
            state_key: self.state_key,
            modifier: self.modifier,
            children,
        }
    }

    /// State key.
    #[must_use]
    pub fn state_key(mut self, key: impl Into<String>) -> Self {
        self.state_key = Some(key.into());
        self
    }
}

impl<C: WidgetTuple> HasModifier for DockArea<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<C: WidgetTuple> Widget for DockArea<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node::default(),
            DockAreaState,
            super::controls::DockDropZoneHighlight::default(),
            crate::theme::ThemedStyle {
                surface: Some(crate::theme::SurfaceRole::Transparent),
                border: Some(crate::theme::BorderRole::None),
                ..default()
            },
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Group)
                .label("Dock Area"),
        ));
        if let Some(key) = self.state_key {
            cmd.insert(crate::persistence::StateKey(key));
        }
        self.modifier.apply(&mut cmd);
        cmd.with_children(|p| {
            self.children.spawn_all(p, env);
        });
        cmd.id()
    }
}
impl<C: WidgetTuple> core::fmt::Debug for DockArea<C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DockArea")
            .field("modifier", &self.modifier)
            .finish_non_exhaustive()
    }
}
