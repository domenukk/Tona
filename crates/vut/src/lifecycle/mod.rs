//! Lifecycle hooks for VUT widgets.
//!
//! Provides `OnMount` and `OnUnmount` entity events that fire when widgets
//! are spawned or despawned. Widgets opt in by attaching [`OnMountHook`] and/or
//! [`OnUnmountHook`] marker components, and consumers register observer systems
//! via the [`WidgetLifecycleExt`] extension trait.

use bevy::prelude::*;

use crate::{events::OnEvent, widget::Widget};

// Marker components

/// Marker component that triggers an `OnMount` event the first frame the
/// entity exists.
#[derive(Component, Debug)]
pub struct OnMountHook;

/// Marker component that triggers an `OnUnmount` event when the entity is
/// about to be despawned.
#[derive(Component, Debug)]
pub struct OnUnmountHook;

// Events removed, using built-in OnAdd/OnRemove

// Plugin

/// Plugin that drives lifecycle hook detection.
///
/// Currently a **no-op** — Bevy's built-in `OnAdd` / `OnRemove` observers handle
/// lifecycle detection automatically. This plugin is retained for API symmetry with
/// other `Vut*Plugin` types and as a future extension point should custom lifecycle
/// systems be needed.
#[derive(Debug)]
pub struct VutLifecyclePlugin;

impl Plugin for VutLifecyclePlugin {
    fn build(&self, _: &mut App) {
        // No-op: Bevy handles OnAdd/OnRemove automatically.
    }
}

// Widget extension trait

/// On unmount widget component.
pub struct OnUnmountWidget<W, Sys, M> {
    widget: W,
    system: Sys,
    phantom: core::marker::PhantomData<M>,
}

impl<W: core::fmt::Debug, Sys, M> core::fmt::Debug for OnUnmountWidget<W, Sys, M> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OnUnmountWidget")
            .field("widget", &self.widget)
            .field("system", &"<function>")
            .finish()
    }
}

impl<W: Widget, Sys, M> Widget for OnUnmountWidget<W, Sys, M>
where
    Sys: bevy::ecs::system::IntoObserverSystem<Remove<OnUnmountHook>, M> + Send + Sync + 'static,
{
    fn spawn(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &crate::environment::VutEnvironment,
    ) -> Entity {
        let e = self.widget.spawn(parent, env);
        parent
            .commands()
            .entity(e)
            .insert(OnUnmountHook)
            .observe(self.system);
        e
    }
}

/// Extension trait adding lifecycle hooks to any VUT widget.
pub trait WidgetLifecycleExt: Widget + Sized {
    /// Registers a system that runs when the widget is first spawned.
    ///
    /// Internally this attaches an [`OnMountHook`] marker and an observer for
    /// the `OnAdd<OnMountHook>` entity event.
    fn on_mount<M, Sys>(
        self,
        system: Sys,
    ) -> crate::widget::InsertBundle<OnEvent<Self>, OnMountHook>
    where
        Sys: bevy::ecs::system::IntoObserverSystem<Add<OnMountHook>, M>,
    {
        use crate::{events::WidgetEventExt, widget::WidgetExt};
        self.observe::<Add<OnMountHook>, M, Sys>(system)
            .insert(OnMountHook)
    }

    /// Registers a system that runs when the widget is despawned.
    ///
    /// Internally this attaches an [`OnUnmountHook`] marker and an observer for
    /// the `OnRemove<OnUnmountHook>` entity event.
    fn on_unmount<M, Sys>(self, system: Sys) -> OnUnmountWidget<Self, Sys, M>
    where
        Sys:
            bevy::ecs::system::IntoObserverSystem<Remove<OnUnmountHook>, M> + Send + Sync + 'static,
    {
        OnUnmountWidget {
            widget: self,
            system,
            phantom: core::marker::PhantomData,
        }
    }
}

// Blanket implementation — every Widget gets lifecycle hooks for free.
impl<W: Widget> WidgetLifecycleExt for W {}
