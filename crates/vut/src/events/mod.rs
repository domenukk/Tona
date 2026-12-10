use core::marker::PhantomData;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{
    focus::FocusActivate,
    signals::{OnChange, SignalId},
    style::{HasModifier, Modifier},
    theme::UiDisabled,
    widget::Widget,
};

/// Widget event ext trait.
pub trait WidgetEventExt: Widget + Sized {
    /// Generic observer attachment matching standard Bevy semantics
    fn observe<E: EventPattern, M, Sys>(self, system: Sys) -> OnEvent<Self>
    where
        Sys: bevy::ecs::system::IntoObserverSystem<E, M>,
    {
        OnEvent {
            widget: self,
            observer: Observer::new(system),
        }
    }

    /// Convenience modifier for left clicks
    fn on_click<M, Sys>(self, system: Sys) -> OnEvent<Self>
    where
        Sys: bevy::ecs::system::IntoObserverSystem<PointerClick, M>,
    {
        self.observe::<PointerClick, M, Sys>(system)
    }

    /// Emits a strongly-typed Bevy [`Message`] whenever this widget is activated via primary
    /// pointer click or keyboard/gamepad/a11y [`FocusActivate`] (suppressed while [`UiDisabled`]).
    fn emit<M>(self, msg: M) -> EmitOnActivate<Self, M>
    where
        M: Message + Clone + Send + Sync + 'static,
    {
        EmitOnActivate { widget: self, msg }
    }

    /// Emits a mapped Bevy [`Message`] whenever the bound [`SignalId<T>`] changes while this widget
    /// remains alive.
    fn on_change_msg<T, M, F>(self, signal: SignalId<T>, map: F) -> EmitOnChange<Self, T, M, F>
    where
        T: Clone + Send + Sync + 'static,
        M: Message + Send + Sync + 'static,
        F: Fn(&T) -> M + Send + Sync + 'static,
    {
        EmitOnChange {
            widget: self,
            signal,
            map,
            _msg: PhantomData,
        }
    }

    /// Semantic alias for [`Self::on_change_msg`] tailored to tab, segmented, and select widgets.
    fn on_select_msg<T, M, F>(self, signal: SignalId<T>, map: F) -> EmitOnChange<Self, T, M, F>
    where
        T: Clone + Send + Sync + 'static,
        M: Message + Send + Sync + 'static,
        F: Fn(&T) -> M + Send + Sync + 'static,
    {
        self.on_change_msg(signal, map)
    }
}

// Any type that is a Widget automatically gets these capabilities
impl<W: Widget> WidgetEventExt for W {}

/// On event component.
#[derive(Component)]
pub struct OnEvent<W> {
    widget: W,
    observer: Observer,
}

impl<W: core::fmt::Debug> core::fmt::Debug for OnEvent<W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OnEvent")
            .field("widget", &self.widget)
            .field("observer", &"<Observer>")
            .finish()
    }
}

impl<W: HasModifier> HasModifier for OnEvent<W> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        self.widget.modifier_mut()
    }
}

impl<W: Widget> Widget for OnEvent<W> {
    fn spawn(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &crate::environment::VutEnvironment,
    ) -> Entity {
        let e = self.widget.spawn(parent, env);
        parent.commands().entity(e).insert(self.observer);
        e
    }
}

/// Widget wrapper that emits a Bevy [`Message`] on primary click or [`FocusActivate`].
#[derive(Debug)]
pub struct EmitOnActivate<W, M> {
    widget: W,
    msg: M,
}

impl<W: HasModifier, M> HasModifier for EmitOnActivate<W, M> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        self.widget.modifier_mut()
    }
}

impl<W, M> Widget for EmitOnActivate<W, M>
where
    W: Widget,
    M: Message + Clone + Send + Sync + 'static,
{
    fn spawn(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &crate::environment::VutEnvironment,
    ) -> Entity {
        let entity = self.widget.spawn(parent, env);
        let click_msg = self.msg.clone();
        let activate_msg = self.msg;
        parent
            .commands()
            .entity(entity)
            .observe(
                move |trigger: On<'_, '_, PointerClick>,
                      disabled_q: Query<'_, '_, &UiDisabled>,
                      arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
                      messages: Option<ResMut<'_, Messages<M>>>| {
                    if trigger.button != PointerButton::Primary {
                        return;
                    }
                    if crate::touch::should_suppress_touch_click(
                        trigger.pointer.id,
                        trigger.entity,
                        arena.as_deref(),
                    ) {
                        return;
                    }
                    if disabled_q.get(trigger.entity).is_ok_and(|d| d.0) {
                        return;
                    }
                    if let Some(mut msgs) = messages {
                        msgs.write(click_msg.clone());
                    } else {
                        tracing::warn!(
                            "Message `{}` not registered via App::add_message; skipping WidgetEventExt::emit",
                            core::any::type_name::<M>()
                        );
                    }
                },
            )
            .observe(
                move |trigger: On<'_, '_, FocusActivate>,
                      disabled_q: Query<'_, '_, &UiDisabled>,
                      messages: Option<ResMut<'_, Messages<M>>>| {
                    if disabled_q.get(trigger.target).is_ok_and(|d| d.0) {
                        return;
                    }
                    if let Some(mut msgs) = messages {
                        msgs.write(activate_msg.clone());
                    } else {
                        tracing::warn!(
                            "Message `{}` not registered via App::add_message; skipping WidgetEventExt::emit",
                            core::any::type_name::<M>()
                        );
                    }
                },
            );
        entity
    }
}

/// Widget wrapper emitting a mapped Bevy [`Message`] when a bound [`SignalId<T>`] changes.
pub struct EmitOnChange<W, T: 'static, M, F> {
    widget: W,
    signal: SignalId<T>,
    map: F,
    _msg: PhantomData<fn() -> M>,
}

impl<W: core::fmt::Debug, T: 'static, M, F> core::fmt::Debug for EmitOnChange<W, T, M, F> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("EmitOnChange")
            .field("widget", &self.widget)
            .field("signal", &self.signal)
            .finish_non_exhaustive()
    }
}

impl<W: HasModifier, T: 'static, M, F> HasModifier for EmitOnChange<W, T, M, F> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        self.widget.modifier_mut()
    }
}

impl<W, T, M, F> Widget for EmitOnChange<W, T, M, F>
where
    W: Widget,
    T: Clone + Send + Sync + 'static,
    M: Message + Send + Sync + 'static,
    F: Fn(&T) -> M + Send + Sync + 'static,
{
    fn spawn(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &crate::environment::VutEnvironment,
    ) -> Entity {
        let widget_entity = self.widget.spawn(parent, env);
        let map = self.map;
        crate::signals::SignalCommandsExt::observe_signal_scoped(
            &mut parent.commands(),
            self.signal.entity(),
            widget_entity,
            move |trigger: On<'_, '_, OnChange<T>>,
                  alive: Query<'_, '_, ()>,
                  messages: Option<ResMut<'_, Messages<M>>>| {
                if alive.get(widget_entity).is_err() {
                    return;
                }
                if let Some(mut msgs) = messages {
                    msgs.write(map(&trigger.new_value));
                } else {
                    tracing::warn!(
                        "Message `{}` not registered via App::add_message; skipping WidgetEventExt::on_change_msg",
                        core::any::type_name::<M>()
                    );
                }
            },
        );
        widget_entity
    }
}

/// A tracker component used to determine if a `LongPress` has occurred
#[derive(Component, Debug, Clone)]
pub struct LongPressTracker {
    /// Timer.
    pub timer: Timer,
    /// Is down.
    pub is_down: bool,
}

impl Default for LongPressTracker {
    fn default() -> Self {
        Self {
            timer: Timer::from_seconds(0.5, TimerMode::Once),
            is_down: false,
        }
    }
}

/// A custom emitted Event representing a long press interaction on a node
#[derive(EntityEvent, Debug, Clone)]
pub struct LongPressEvent {
    /// Target.
    #[event_target]
    pub target: Entity,
}

/// Plugin that adds the long press tracking systems bridging `PointerDown` and `PointerUp`
#[derive(Debug)]
pub struct VutEventsPlugin;

impl Plugin for VutEventsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            update_long_press_trackers.run_if(any_with_component::<LongPressTracker>),
        );
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn update_long_press_trackers(
    time: Res<'_, Time>,
    mut commands: Commands<'_, '_>,
    mut q: Query<'_, '_, (Entity, &mut LongPressTracker)>,
) {
    for (entity, mut tracker) in &mut q {
        if tracker.as_ref().is_down {
            tracker.timer.tick(time.delta());
            if tracker.timer.just_finished() {
                commands
                    .entity(entity)
                    .trigger(|e| LongPressEvent { target: e });
                tracker.is_down = false; // Prevents multiple rapid triggers 
            }
        }
    }
}
