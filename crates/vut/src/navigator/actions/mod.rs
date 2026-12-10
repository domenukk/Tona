//! Imperative [`NavigatorCommandsExt`] and declarative [`WidgetNavigatorExt`] navigation bindings.
//!
//! Supports `on_nav_push`, `on_nav_pop`, `on_nav_pop_with_result`, `on_nav_pop_to_depth`,
//! `on_nav_forward`, `on_nav_select_tab`, `guard_pop_signal`, and `hero_tag`.

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use vut_core::PageTransitionSpec;

use super::{
    HeroTag, NavRoute, NavigateForward, NavigatePop, NavigatePopForced, NavigatePopToDepth,
    NavigatePopToRoot, NavigatePush, NavigateReplace, NavigateReset, NavigateSelectTab,
    NavigationPopGuard, NavigatorHost, RouteResult,
};
use crate::{
    environment::VutEnvironment,
    focus::FocusActivate,
    signals::OnChange,
    style::{HasModifier, Modifier},
    theme::UiDisabled,
    widget::{InsertBundle, Widget, WidgetExt},
};

/// Imperative navigation helpers on Bevy [`Commands`].
pub trait NavigatorCommandsExt {
    /// Pushes `route` onto `navigator` using its default transition.
    fn nav_push<R: NavRoute>(&mut self, navigator: Entity, route: R);

    /// Pushes `route` onto `navigator` only if it differs from the current active route.
    fn nav_push_dedup<R: NavRoute>(&mut self, navigator: Entity, route: R);

    /// Pushes `route` onto `navigator` with a custom one-shot [`PageTransitionSpec`].
    fn nav_push_with<R: NavRoute>(
        &mut self,
        navigator: Entity,
        route: R,
        transition: PageTransitionSpec,
    );

    /// Pops the top route off `navigator` if `can_pop()` is `true` (respecting [`NavigationPopGuard`]).
    fn nav_pop(&mut self, navigator: Entity);

    /// Unconditionally pops `navigator`, bypassing any [`NavigationPopGuard`].
    fn nav_pop_force(&mut self, navigator: Entity);

    /// Pops `navigator` (respecting [`NavigationPopGuard`]) and, if the pop succeeded, emits a
    /// strongly-typed [`RouteResult<T>`] event on `navigator` after the parent screen remounts.
    fn nav_pop_with_result<T: Clone + core::fmt::Debug + Send + Sync + 'static>(
        &mut self,
        navigator: Entity,
        value: T,
    );

    /// Unconditionally pops `navigator` (bypassing [`NavigationPopGuard`]) and emits [`RouteResult<T>`].
    fn nav_pop_force_with_result<T: Clone + core::fmt::Debug + Send + Sync + 'static>(
        &mut self,
        navigator: Entity,
        value: T,
    );

    /// Advances `navigator` forward onto the most recently popped route entry, if available.
    fn nav_forward(&mut self, navigator: Entity);

    /// Pops `navigator` directly back to its root screen in a single transition (respecting [`NavigationPopGuard`]).
    fn nav_pop_to_root(&mut self, navigator: Entity);

    /// Pops `navigator` down to `target_depth` (`1` = root, respecting [`NavigationPopGuard`]).
    fn nav_pop_to_depth(&mut self, navigator: Entity, target_depth: usize);

    /// Selects top-level tab `index` on a multi-tab `navigator`.
    fn nav_select_tab(&mut self, navigator: Entity, index: usize);

    /// Pushes `route` onto `navigator` with an upward [`PageTransitionSpec::vertical_sheet()`] transition.
    fn nav_push_sheet<R: NavRoute>(&mut self, navigator: Entity, route: R) {
        self.nav_push_with(navigator, route, PageTransitionSpec::vertical_sheet());
    }

    /// Pushes a translucent modal sheet `route` keeping the scaled, dimmed parent screen underneath.
    fn nav_push_modal_sheet<R: NavRoute>(&mut self, navigator: Entity, route: R) {
        self.nav_push_with(navigator, route, PageTransitionSpec::modal_sheet());
    }

    /// Replaces the current top route of `navigator` in place without increasing stack depth.
    fn nav_replace<R: NavRoute>(&mut self, navigator: Entity, route: R);

    /// Replaces the current top route using an explicit [`PageTransitionSpec`].
    fn nav_replace_with<R: NavRoute>(
        &mut self,
        navigator: Entity,
        route: R,
        transition: PageTransitionSpec,
    );

    /// Clears the entire back-stack of `navigator` and resets to `route`.
    fn nav_reset<R: NavRoute>(&mut self, navigator: Entity, route: R);

    /// Clears the back-stack and resets to `route` with an explicit [`PageTransitionSpec`].
    fn nav_reset_with<R: NavRoute>(
        &mut self,
        navigator: Entity,
        route: R,
        transition: PageTransitionSpec,
    );
}

impl NavigatorCommandsExt for Commands<'_, '_> {
    fn nav_push<R: NavRoute>(&mut self, navigator: Entity, route: R) {
        self.entity(navigator).trigger(move |target| NavigatePush {
            navigator: target,
            route,
            transition: None,
            dedup: false,
        });
    }

    fn nav_push_dedup<R: NavRoute>(&mut self, navigator: Entity, route: R) {
        self.entity(navigator).trigger(move |target| NavigatePush {
            navigator: target,
            route,
            transition: None,
            dedup: true,
        });
    }

    fn nav_push_with<R: NavRoute>(
        &mut self,
        navigator: Entity,
        route: R,
        transition: PageTransitionSpec,
    ) {
        self.entity(navigator).trigger(move |target| NavigatePush {
            navigator: target,
            route,
            transition: Some(transition),
            dedup: false,
        });
    }

    fn nav_pop(&mut self, navigator: Entity) {
        self.entity(navigator)
            .trigger(|target| NavigatePop { navigator: target });
    }

    fn nav_pop_force(&mut self, navigator: Entity) {
        self.entity(navigator)
            .trigger(|target| NavigatePopForced { navigator: target });
    }

    fn nav_pop_with_result<T: Clone + core::fmt::Debug + Send + Sync + 'static>(
        &mut self,
        navigator: Entity,
        value: T,
    ) {
        self.queue(move |world: &mut World| {
            pop_and_emit_result(world, navigator, false, value);
        });
    }

    fn nav_pop_force_with_result<T: Clone + core::fmt::Debug + Send + Sync + 'static>(
        &mut self,
        navigator: Entity,
        value: T,
    ) {
        self.queue(move |world: &mut World| {
            pop_and_emit_result(world, navigator, true, value);
        });
    }

    fn nav_forward(&mut self, navigator: Entity) {
        self.entity(navigator)
            .trigger(|target| NavigateForward { navigator: target });
    }

    fn nav_pop_to_root(&mut self, navigator: Entity) {
        self.entity(navigator)
            .trigger(|target| NavigatePopToRoot { navigator: target });
    }

    fn nav_pop_to_depth(&mut self, navigator: Entity, target_depth: usize) {
        self.entity(navigator)
            .trigger(move |target| NavigatePopToDepth {
                navigator: target,
                target_depth,
            });
    }

    fn nav_select_tab(&mut self, navigator: Entity, index: usize) {
        self.entity(navigator)
            .trigger(move |target| NavigateSelectTab {
                navigator: target,
                index,
            });
    }

    fn nav_replace<R: NavRoute>(&mut self, navigator: Entity, route: R) {
        self.entity(navigator)
            .trigger(move |target| NavigateReplace {
                navigator: target,
                route,
                transition: None,
            });
    }

    fn nav_replace_with<R: NavRoute>(
        &mut self,
        navigator: Entity,
        route: R,
        transition: PageTransitionSpec,
    ) {
        self.entity(navigator)
            .trigger(move |target| NavigateReplace {
                navigator: target,
                route,
                transition: Some(transition),
            });
    }

    fn nav_reset<R: NavRoute>(&mut self, navigator: Entity, route: R) {
        self.entity(navigator).trigger(move |target| NavigateReset {
            navigator: target,
            route,
            transition: None,
        });
    }

    fn nav_reset_with<R: NavRoute>(
        &mut self,
        navigator: Entity,
        route: R,
        transition: PageTransitionSpec,
    ) {
        self.entity(navigator).trigger(move |target| NavigateReset {
            navigator: target,
            route,
            transition: Some(transition),
        });
    }
}

fn pop_and_emit_result<T: Clone + core::fmt::Debug + Send + Sync + 'static>(
    world: &mut World,
    navigator: Entity,
    force: bool,
    value: T,
) {
    let Some(host_before) = world.get::<NavigatorHost>(navigator) else {
        return;
    };
    if !host_before.can_pop {
        return;
    }
    let prev_slot = host_before.active_slot;
    if force {
        world
            .entity_mut(navigator)
            .trigger(|target| NavigatePopForced { navigator: target });
    } else {
        world
            .entity_mut(navigator)
            .trigger(|target| NavigatePop { navigator: target });
    }
    world.flush();

    let next_slot = world
        .get::<NavigatorHost>(navigator)
        .and_then(|h| h.active_slot);
    if next_slot != prev_slot && world.get_entity(navigator).is_ok() {
        world
            .entity_mut(navigator)
            .trigger(move |target| RouteResult {
                navigator: target,
                value,
            });
        world.flush();
    }
}

#[derive(Clone)]
pub(crate) enum WidgetNavBinding<R> {
    Push {
        route: R,
        transition: Option<PageTransitionSpec>,
        dedup: bool,
    },
    Replace(R),
    Reset(R),
}

#[derive(Clone, Copy)]
pub(crate) enum WidgetNavSimpleBinding {
    Pop,
    PopForced,
    Forward,
    PopToRoot,
    PopToDepth(usize),
    SelectTab(usize),
}

/// Wrapper widget attaching pointer-click and keyboard/gamepad activation navigation triggers.
pub struct OnNavActionWidget<W, R> {
    widget: W,
    navigator: Entity,
    binding: WidgetNavBinding<R>,
}

impl<W: core::fmt::Debug, R: core::fmt::Debug> core::fmt::Debug for OnNavActionWidget<W, R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OnNavActionWidget")
            .field("widget", &self.widget)
            .field("navigator", &self.navigator)
            .finish_non_exhaustive()
    }
}

impl<W: HasModifier, R> HasModifier for OnNavActionWidget<W, R> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        self.widget.modifier_mut()
    }
}

impl<W: Widget, R: NavRoute> Widget for OnNavActionWidget<W, R> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let entity = self.widget.spawn(parent, env);
        let nav = self.navigator;
        let click_binding = self.binding.clone();
        let activate_binding = self.binding;

        parent
            .commands()
            .entity(entity)
            .observe(
                move |trigger: On<'_, '_, PointerClick>,
                      arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
                      disabled_q: Query<'_, '_, &UiDisabled>,
                      mut commands: Commands<'_, '_>| {
                    if crate::touch::should_suppress_touch_click(
                        trigger.pointer.id,
                        trigger.entity,
                        arena.as_deref(),
                    ) || disabled_q.get(trigger.entity).is_ok_and(|d| d.0)
                    {
                        return;
                    }
                    dispatch_widget_binding(&mut commands, nav, &click_binding);
                },
            )
            .observe(
                move |trigger: On<'_, '_, FocusActivate>,
                      disabled_q: Query<'_, '_, &UiDisabled>,
                      mut commands: Commands<'_, '_>| {
                    if disabled_q.get(trigger.target).is_ok_and(|d| d.0) {
                        return;
                    }
                    dispatch_widget_binding(&mut commands, nav, &activate_binding);
                },
            );
        entity
    }
}

fn dispatch_widget_binding<R: NavRoute>(
    commands: &mut Commands<'_, '_>,
    navigator: Entity,
    binding: &WidgetNavBinding<R>,
) {
    match binding {
        WidgetNavBinding::Push {
            route,
            transition,
            dedup,
        } => {
            let r = route.clone();
            let tr = *transition;
            let dd = *dedup;
            commands
                .entity(navigator)
                .trigger(move |target| NavigatePush {
                    navigator: target,
                    route: r,
                    transition: tr,
                    dedup: dd,
                });
        }
        WidgetNavBinding::Replace(route) => {
            commands.nav_replace(navigator, route.clone());
        }
        WidgetNavBinding::Reset(route) => {
            commands.nav_reset(navigator, route.clone());
        }
    }
}

/// Wrapper widget attaching non-generic back/forward/tab triggers (`PointerClick` + `FocusActivate`).
pub struct OnNavSimpleWidget<W> {
    widget: W,
    navigator: Entity,
    binding: WidgetNavSimpleBinding,
}

impl<W: core::fmt::Debug> core::fmt::Debug for OnNavSimpleWidget<W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OnNavSimpleWidget")
            .field("widget", &self.widget)
            .field("navigator", &self.navigator)
            .finish_non_exhaustive()
    }
}

impl<W: HasModifier> HasModifier for OnNavSimpleWidget<W> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        self.widget.modifier_mut()
    }
}

impl<W: Widget> Widget for OnNavSimpleWidget<W> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let entity = self.widget.spawn(parent, env);
        let nav = self.navigator;
        let binding = self.binding;

        parent
            .commands()
            .entity(entity)
            .observe(
                move |trigger: On<'_, '_, PointerClick>,
                      arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
                      disabled_q: Query<'_, '_, &UiDisabled>,
                      mut commands: Commands<'_, '_>| {
                    if crate::touch::should_suppress_touch_click(
                        trigger.pointer.id,
                        trigger.entity,
                        arena.as_deref(),
                    ) || disabled_q.get(trigger.entity).is_ok_and(|d| d.0)
                    {
                        return;
                    }
                    dispatch_simple_binding(&mut commands, nav, binding);
                },
            )
            .observe(
                move |trigger: On<'_, '_, FocusActivate>,
                      disabled_q: Query<'_, '_, &UiDisabled>,
                      mut commands: Commands<'_, '_>| {
                    if disabled_q.get(trigger.target).is_ok_and(|d| d.0) {
                        return;
                    }
                    dispatch_simple_binding(&mut commands, nav, binding);
                },
            );
        entity
    }
}

fn dispatch_simple_binding(
    commands: &mut Commands<'_, '_>,
    nav: Entity,
    binding: WidgetNavSimpleBinding,
) {
    match binding {
        WidgetNavSimpleBinding::Pop => commands.nav_pop(nav),
        WidgetNavSimpleBinding::PopForced => commands.nav_pop_force(nav),
        WidgetNavSimpleBinding::Forward => commands.nav_forward(nav),
        WidgetNavSimpleBinding::PopToRoot => commands.nav_pop_to_root(nav),
        WidgetNavSimpleBinding::PopToDepth(d) => commands.nav_pop_to_depth(nav, d),
        WidgetNavSimpleBinding::SelectTab(idx) => commands.nav_select_tab(nav, idx),
    }
}

/// Wrapper widget popping `navigator` and emitting a typed [`RouteResult<T>`] when activated.
#[derive(Debug)]
pub struct OnNavResultWidget<W, T> {
    widget: W,
    navigator: Entity,
    value: T,
}

impl<W: HasModifier, T> HasModifier for OnNavResultWidget<W, T> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        self.widget.modifier_mut()
    }
}

impl<W: Widget, T: Clone + core::fmt::Debug + Send + Sync + 'static> Widget
    for OnNavResultWidget<W, T>
{
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let entity = self.widget.spawn(parent, env);
        let nav = self.navigator;
        let click_val = self.value.clone();
        let activate_val = self.value;

        parent
            .commands()
            .entity(entity)
            .observe(
                move |trigger: On<'_, '_, PointerClick>,
                      arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
                      disabled_q: Query<'_, '_, &UiDisabled>,
                      mut commands: Commands<'_, '_>| {
                    if crate::touch::should_suppress_touch_click(
                        trigger.pointer.id,
                        trigger.entity,
                        arena.as_deref(),
                    ) || disabled_q.get(trigger.entity).is_ok_and(|d| d.0)
                    {
                        return;
                    }
                    commands.nav_pop_with_result(nav, click_val.clone());
                },
            )
            .observe(
                move |trigger: On<'_, '_, FocusActivate>,
                      disabled_q: Query<'_, '_, &UiDisabled>,
                      mut commands: Commands<'_, '_>| {
                    if disabled_q.get(trigger.target).is_ok_and(|d| d.0) {
                        return;
                    }
                    commands.nav_pop_with_result(nav, activate_val.clone());
                },
            );
        entity
    }
}

/// Wrapper widget attaching a signal-driven [`NavigationPopGuard`] onto any screen or form widget.
#[derive(Debug)]
pub struct PopGuardSignalWidget<W> {
    widget: W,
    initial_blocked: bool,
    signal: Entity,
}

impl<W: HasModifier> HasModifier for PopGuardSignalWidget<W> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        self.widget.modifier_mut()
    }
}

impl<W: Widget> Widget for PopGuardSignalWidget<W> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let entity = self.widget.spawn(parent, env);
        let sig = self.signal;
        parent
            .commands()
            .entity(entity)
            .insert(NavigationPopGuard::new(self.initial_blocked));
        parent.commands().queue(move |world: &mut World| {
            if let Some(current) = world
                .get::<crate::signals::Signal<bool>>(sig)
                .map(|s| *s.get())
                && let Some(mut guard) = world.get_mut::<NavigationPopGuard>(entity)
            {
                guard.blocked = current;
            }
        });
        crate::signals::SignalCommandsExt::observe_signal_scoped(
            &mut parent.commands(),
            sig,
            entity,
            move |trigger: On<'_, '_, OnChange<bool>>,
                  mut guards: Query<'_, '_, &mut NavigationPopGuard>| {
                if let Ok(mut guard) = guards.get_mut(entity) {
                    guard.blocked = trigger.new_value;
                }
            },
        );
        entity
    }
}

/// Declarative widget extension trait wiring buttons/tiles, pop-guards, and [`HeroTag`]s to a [`Navigator`](super::Navigator).
pub trait WidgetNavigatorExt: Widget + Sized {
    /// Pushes `route` onto `navigator` when clicked or keyboard/gamepad-activated.
    #[must_use]
    fn on_nav_push<R: NavRoute>(self, navigator: Entity, route: R) -> OnNavActionWidget<Self, R> {
        OnNavActionWidget {
            widget: self,
            navigator,
            binding: WidgetNavBinding::Push {
                route,
                transition: None,
                dedup: false,
            },
        }
    }

    /// Deduplicated push: pushes `route` onto `navigator` only when not already active.
    #[must_use]
    fn on_nav_push_dedup<R: NavRoute>(
        self,
        navigator: Entity,
        route: R,
    ) -> OnNavActionWidget<Self, R> {
        OnNavActionWidget {
            widget: self,
            navigator,
            binding: WidgetNavBinding::Push {
                route,
                transition: None,
                dedup: true,
            },
        }
    }

    /// Pushes `route` onto `navigator` with a custom [`PageTransitionSpec`].
    #[must_use]
    fn on_nav_push_with<R: NavRoute>(
        self,
        navigator: Entity,
        route: R,
        transition: PageTransitionSpec,
    ) -> OnNavActionWidget<Self, R> {
        OnNavActionWidget {
            widget: self,
            navigator,
            binding: WidgetNavBinding::Push {
                route,
                transition: Some(transition),
                dedup: false,
            },
        }
    }

    /// Pushes `route` onto `navigator` as an upward modal sheet (`PageTransitionSpec::vertical_sheet()`).
    #[must_use]
    fn on_nav_push_sheet<R: NavRoute>(
        self,
        navigator: Entity,
        route: R,
    ) -> OnNavActionWidget<Self, R> {
        self.on_nav_push_with(navigator, route, PageTransitionSpec::vertical_sheet())
    }

    /// Pops the top route off `navigator` (respecting [`NavigationPopGuard`]).
    #[must_use]
    fn on_nav_pop(self, navigator: Entity) -> OnNavSimpleWidget<Self> {
        OnNavSimpleWidget {
            widget: self,
            navigator,
            binding: WidgetNavSimpleBinding::Pop,
        }
    }

    /// Unconditionally pops `navigator`, bypassing [`NavigationPopGuard`] (e.g. "Discard Changes").
    #[must_use]
    fn on_nav_pop_force(self, navigator: Entity) -> OnNavSimpleWidget<Self> {
        OnNavSimpleWidget {
            widget: self,
            navigator,
            binding: WidgetNavSimpleBinding::PopForced,
        }
    }

    /// Pops `navigator` (respecting [`NavigationPopGuard`]) and delivers `value` via [`RouteResult<T>`].
    #[must_use]
    fn on_nav_pop_with_result<T: Clone + core::fmt::Debug + Send + Sync + 'static>(
        self,
        navigator: Entity,
        value: T,
    ) -> OnNavResultWidget<Self, T> {
        OnNavResultWidget {
            widget: self,
            navigator,
            value,
        }
    }

    /// Advances `navigator` forward onto its most recently popped route entry.
    #[must_use]
    fn on_nav_forward(self, navigator: Entity) -> OnNavSimpleWidget<Self> {
        OnNavSimpleWidget {
            widget: self,
            navigator,
            binding: WidgetNavSimpleBinding::Forward,
        }
    }

    /// Pops `navigator` directly to its root screen.
    #[must_use]
    fn on_nav_pop_to_root(self, navigator: Entity) -> OnNavSimpleWidget<Self> {
        OnNavSimpleWidget {
            widget: self,
            navigator,
            binding: WidgetNavSimpleBinding::PopToRoot,
        }
    }

    /// Pops `navigator` down to `target_depth` (`1` = root).
    #[must_use]
    fn on_nav_pop_to_depth(
        self,
        navigator: Entity,
        target_depth: usize,
    ) -> OnNavSimpleWidget<Self> {
        OnNavSimpleWidget {
            widget: self,
            navigator,
            binding: WidgetNavSimpleBinding::PopToDepth(target_depth),
        }
    }

    /// Switches `navigator` to top-level tab `index`.
    #[must_use]
    fn on_nav_select_tab(self, navigator: Entity, index: usize) -> OnNavSimpleWidget<Self> {
        OnNavSimpleWidget {
            widget: self,
            navigator,
            binding: WidgetNavSimpleBinding::SelectTab(index),
        }
    }

    /// Replaces the top route of `navigator` when clicked or keyboard/gamepad-activated.
    #[must_use]
    fn on_nav_replace<R: NavRoute>(
        self,
        navigator: Entity,
        route: R,
    ) -> OnNavActionWidget<Self, R> {
        OnNavActionWidget {
            widget: self,
            navigator,
            binding: WidgetNavBinding::Replace(route),
        }
    }

    /// Resets `navigator` to a new root `route` when clicked or keyboard/gamepad-activated.
    #[must_use]
    fn on_nav_reset<R: NavRoute>(self, navigator: Entity, route: R) -> OnNavActionWidget<Self, R> {
        OnNavActionWidget {
            widget: self,
            navigator,
            binding: WidgetNavBinding::Reset(route),
        }
    }

    /// Attaches a reactive [`NavigationPopGuard`] bound to a `Signal<bool>` (`is_dirty`).
    #[must_use]
    fn guard_pop_signal(self, initial_blocked: bool, signal: Entity) -> PopGuardSignalWidget<Self> {
        PopGuardSignalWidget {
            widget: self,
            initial_blocked,
            signal,
        }
    }

    /// Attaches a reactive [`NavigationPopGuard`] bound to a strongly-typed [`SignalId<bool>`](crate::signals::SignalId).
    #[must_use]
    fn guard_pop_signal_id(
        self,
        initial_blocked: bool,
        signal: crate::signals::SignalId<bool>,
    ) -> PopGuardSignalWidget<Self> {
        self.guard_pop_signal(initial_blocked, signal.entity())
    }

    /// Tags this widget as a zero-allocation shared-element [`HeroTag`] morphing smoothly across route transitions.
    #[must_use]
    fn hero_tag(self, tag: impl AsRef<str>) -> InsertBundle<Self, HeroTag> {
        self.insert(HeroTag::new(tag))
    }
}

impl<W: Widget> WidgetNavigatorExt for W {}
