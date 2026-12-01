//! Zero-overhead strongly-typed reactive [`Signal`], `Copy` [`SignalId<T>`], NaN-safe [`SignalEq`],
//! and [`OnChange<T>`] triggers.

use alloc::borrow::Cow;
use core::{
    fmt,
    hash::{Hash, Hasher},
    marker::PhantomData,
};

use bevy::prelude::*;

/// Trait for NaN-aware equality comparison used by the signal system.
///
/// `PartialEq` considers `NaN != NaN`, which would cause spurious `OnChange`
/// triggers. This trait treats two `NaN` values as equal with zero `Any` downcasting.
pub trait SignalEq {
    /// Returns `true` when `self` and `other` represent the same reactive signal value.
    fn signal_eq(&self, other: &Self) -> bool;
}

impl SignalEq for f32 {
    #[inline]
    fn signal_eq(&self, other: &Self) -> bool {
        *self == *other || (self.is_nan() && other.is_nan())
    }
}

impl SignalEq for f64 {
    #[inline]
    fn signal_eq(&self, other: &Self) -> bool {
        *self == *other || (self.is_nan() && other.is_nan())
    }
}

macro_rules! impl_signal_eq_via_partial_eq {
    ($($ty:ty),* $(,)?) => {
        $(
            impl SignalEq for $ty {
                #[inline]
                fn signal_eq(&self, other: &Self) -> bool {
                    self == other
                }
            }
        )*
    };
}

impl_signal_eq_via_partial_eq!(
    bool,
    char,
    u8,
    u16,
    u32,
    u64,
    u128,
    usize,
    i8,
    i16,
    i32,
    i64,
    i128,
    isize,
    String,
    Cow<'static, str>,
    Entity,
    Color,
);

impl SignalEq for Vec2 {
    #[inline]
    fn signal_eq(&self, other: &Self) -> bool {
        self.x.signal_eq(&other.x) && self.y.signal_eq(&other.y)
    }
}

impl SignalEq for Vec3 {
    #[inline]
    fn signal_eq(&self, other: &Self) -> bool {
        self.x.signal_eq(&other.x) && self.y.signal_eq(&other.y) && self.z.signal_eq(&other.z)
    }
}

impl<T: SignalEq> SignalEq for Option<T> {
    #[inline]
    fn signal_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Some(a), Some(b)) => a.signal_eq(b),
            (None, None) => true,
            _ => false,
        }
    }
}

impl<T: SignalEq> SignalEq for Vec<T> {
    #[inline]
    fn signal_eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().zip(other.iter()).all(|(a, b)| a.signal_eq(b))
    }
}

/// Zero-cost `Copy` strongly-typed handle referencing a [`Signal<T>`] entity (`size_of == 8 B`).
///
/// Prevents type-mismatch bugs at compile time (passing a `SignalId<f32>` where `SignalId<bool>`
/// is expected fails to compile) while remaining seamlessly convertible to `Entity` for legacy
/// APIs via `From<SignalId<T>> for Entity`.
pub struct SignalId<T: 'static> {
    entity: Entity,
    _marker: PhantomData<fn() -> T>,
}

impl<T: 'static> Clone for SignalId<T> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static> Copy for SignalId<T> {}

impl<T: 'static> PartialEq for SignalId<T> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.entity == other.entity
    }
}

impl<T: 'static> Eq for SignalId<T> {}

impl<T: 'static> Hash for SignalId<T> {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.entity.hash(state);
    }
}

impl<T: 'static> fmt::Debug for SignalId<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SignalId").field(&self.entity).finish()
    }
}

impl<T: 'static> SignalId<T> {
    /// Wraps an existing signal [`Entity`] in a strongly-typed [`SignalId<T>`].
    #[inline]
    #[must_use]
    pub const fn from_entity(entity: Entity) -> Self {
        Self {
            entity,
            _marker: PhantomData,
        }
    }

    /// Returns the underlying Bevy [`Entity`].
    #[inline]
    #[must_use]
    pub const fn entity(self) -> Entity {
        self.entity
    }
}

impl<T: 'static> From<SignalId<T>> for Entity {
    #[inline]
    fn from(id: SignalId<T>) -> Self {
        id.entity
    }
}

/// Legacy helper preserving NaN-aware equality for untyped `Entity`-based `set_signal`.
fn signal_ne<T: PartialEq + 'static>(a: &T, b: &T) -> bool {
    use core::any::Any;
    let any_a: &dyn Any = a;
    let any_b: &dyn Any = b;
    if let (Some(a_f32), Some(b_f32)) = (any_a.downcast_ref::<f32>(), any_b.downcast_ref::<f32>()) {
        return !a_f32.signal_eq(b_f32);
    }
    if let (Some(a_f64), Some(b_f64)) = (any_a.downcast_ref::<f64>(), any_b.downcast_ref::<f64>()) {
        return !a_f64.signal_eq(b_f64);
    }
    a != b
}

/// A dynamic value attached to an Entity that triggers an [`OnChange<T>`] event
/// when modified, ensuring downstream observers only update on a true difference.
#[derive(Component, Debug)]
pub struct Signal<T: PartialEq + Send + Sync + 'static> {
    /// Current reactive value.
    pub value: T,
}

impl<T: PartialEq + Send + Sync + 'static> Signal<T> {
    /// Creates a new [`Signal`] holding `value`.
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self { value }
    }

    /// Borrows the current reactive signal value.
    #[must_use]
    #[inline]
    pub const fn get(&self) -> &T {
        &self.value
    }
}

/// Event triggered by [`SignalCommandsExt::set_signal`] / [`SignalCommandsExt::set_signal_typed`]
/// strictly when a signal's value changes.
#[derive(bevy::prelude::EntityEvent, Debug, Clone)]
pub struct OnChange<T: Send + Sync + 'static> {
    /// Owning signal entity.
    #[event_target]
    pub target: Entity,
    /// Updated value.
    pub new_value: T,
}

/// Tracks external-entity [`Observer`]s owned by a widget entity for automatic despawn cleanup.
///
/// Unmounting a lazy [`Navigator`](crate::Navigator) screen or widget subtree despawns every
/// subscribed signal observer (`0` leaked `Observer` entities, `0` heap alloc for single-signal widgets).
#[derive(Component, Debug, Default)]
#[component(on_despawn = cleanup_scoped_signal_observers)]
pub struct ScopedSignalObservers {
    first: Option<Entity>,
    extra: Vec<Entity>,
}

fn cleanup_scoped_signal_observers(
    mut world: bevy::ecs::world::DeferredWorld<'_>,
    ctx: bevy::ecs::lifecycle::HookContext,
) {
    let (first, extra) =
        world
            .get::<ScopedSignalObservers>(ctx.entity)
            .map_or((None, Vec::new()), |s| {
                let tail = if s.extra.is_empty() {
                    Vec::new()
                } else {
                    s.extra.clone()
                };
                (s.first, tail)
            });
    if first.is_none() && extra.is_empty() {
        return;
    }
    world.commands().queue(move |w: &mut World| {
        if let Some(obs) = first
            && w.get_entity(obs).is_ok()
        {
            w.despawn(obs);
        }
        for obs in extra {
            if w.get_entity(obs).is_ok() {
                w.despawn(obs);
            }
        }
    });
}

/// Extension trait on Bevy [`Commands`] for spawning, updating, and scoped-observing typed reactive signals.
pub trait SignalCommandsExt {
    /// Spawns a [`Signal<T>`] entity and returns its zero-cost `Copy` [`SignalId<T>`].
    fn spawn_signal<T: PartialEq + Send + Sync + 'static>(&mut self, initial: T) -> SignalId<T>;

    /// Updates a typed [`SignalId<T>`] using [`SignalEq`] with zero `Any` downcasting, emitting
    /// [`OnChange<T>`] strictly when the value changed.
    fn set_signal_typed<T: SignalEq + PartialEq + Clone + Send + Sync + 'static>(
        &mut self,
        signal: SignalId<T>,
        new_value: T,
    );

    /// Updates a signal referenced by `Entity` or [`SignalId<T>`], emitting [`OnChange<T>`]
    /// strictly when the value changed.
    fn set_signal<T: PartialEq + Clone + Send + Sync + 'static>(
        &mut self,
        entity: impl Into<Entity>,
        new_value: T,
    );

    /// Attaches an [`Observer`] watching `signal` whose lifetime is bound to `owner`:
    /// despawning `owner` (such as when a lazy [`Navigator`](crate::Navigator) screen unmounts)
    /// automatically despawns the observer entity so long-lived signals never leak dead observers.
    fn observe_signal_scoped<M>(
        &mut self,
        signal: impl Into<Entity>,
        owner: Entity,
        observer: impl bevy::ecs::observer::IntoEntityObserver<M>,
    );
}

#[cfg(feature = "throttler")]
#[inline]
fn notify_data_redraw(world: &mut World) {
    crate::throttler::wake_world_for_data(world);
}

#[cfg(not(feature = "throttler"))]
#[inline]
const fn notify_data_redraw(_world: &World) {}

impl SignalCommandsExt for Commands<'_, '_> {
    fn spawn_signal<T: PartialEq + Send + Sync + 'static>(&mut self, initial: T) -> SignalId<T> {
        let ent = self.spawn(Signal::new(initial)).id();
        SignalId::from_entity(ent)
    }

    fn set_signal_typed<T: SignalEq + PartialEq + Clone + Send + Sync + 'static>(
        &mut self,
        signal: SignalId<T>,
        new_value: T,
    ) {
        let entity = signal.entity();
        self.queue(move |world: &mut World| {
            let diff = if let Some(mut sig) = world.get_mut::<Signal<T>>(entity)
                && !sig.value.signal_eq(&new_value)
            {
                sig.value = new_value.clone();
                true
            } else {
                false
            };
            if diff {
                notify_data_redraw(world);
                world.entity_mut(entity).trigger(|e| OnChange {
                    target: e,
                    new_value,
                });
            }
        });
    }

    fn set_signal<T: PartialEq + Clone + Send + Sync + 'static>(
        &mut self,
        entity: impl Into<Entity>,
        new_value: T,
    ) {
        let entity = entity.into();
        self.queue(move |world: &mut World| {
            let diff = if let Some(mut signal) = world.get_mut::<Signal<T>>(entity)
                && signal_ne(&signal.value, &new_value)
            {
                signal.value = new_value.clone();
                true
            } else {
                false
            };
            if diff {
                notify_data_redraw(world);
                world.entity_mut(entity).trigger(|e| OnChange {
                    target: e,
                    new_value,
                });
            }
        });
    }

    fn observe_signal_scoped<M>(
        &mut self,
        signal: impl Into<Entity>,
        owner: Entity,
        observer: impl bevy::ecs::observer::IntoEntityObserver<M>,
    ) {
        let signal_entity = signal.into();
        self.queue(move |world: &mut World| {
            if world.get_entity(signal_entity).is_err() || world.get_entity(owner).is_err() {
                return;
            }
            let obs_bundle = observer.into_observer_for_entity(signal_entity);
            let obs_entity = world.spawn(obs_bundle).id();
            if let Some(mut scoped) = world.get_mut::<ScopedSignalObservers>(owner) {
                if scoped.first.is_none() {
                    scoped.first = Some(obs_entity);
                } else {
                    scoped.extra.push(obs_entity);
                }
            } else {
                world.entity_mut(owner).insert(ScopedSignalObservers {
                    first: Some(obs_entity),
                    extra: Vec::new(),
                });
            }
        });
    }
}

/// Extension trait on Bevy [`World`] for spawning, reading, and mutating typed [`SignalId<T>`]s.
pub trait SignalWorldExt {
    /// Spawns a [`Signal<T>`] entity and returns its [`SignalId<T>`].
    fn spawn_signal<T: PartialEq + Send + Sync + 'static>(&mut self, initial: T) -> SignalId<T>;

    /// Reads the current value of `signal`, if the entity is alive.
    fn get_signal<T: PartialEq + Send + Sync + 'static>(&self, signal: SignalId<T>) -> Option<&T>;

    /// Mutates `signal` using [`SignalEq`] (zero `Any` downcast) and triggers [`OnChange<T>`] on diff.
    fn set_signal_typed<T: SignalEq + PartialEq + Clone + Send + Sync + 'static>(
        &mut self,
        signal: SignalId<T>,
        new_value: T,
    );
}

impl SignalWorldExt for World {
    fn spawn_signal<T: PartialEq + Send + Sync + 'static>(&mut self, initial: T) -> SignalId<T> {
        let ent = self.spawn(Signal::new(initial)).id();
        SignalId::from_entity(ent)
    }

    fn get_signal<T: PartialEq + Send + Sync + 'static>(&self, signal: SignalId<T>) -> Option<&T> {
        self.get::<Signal<T>>(signal.entity()).map(|s| &s.value)
    }

    fn set_signal_typed<T: SignalEq + PartialEq + Clone + Send + Sync + 'static>(
        &mut self,
        signal: SignalId<T>,
        new_value: T,
    ) {
        let entity = signal.entity();
        let diff = if let Some(mut sig) = self.get_mut::<Signal<T>>(entity)
            && !sig.value.signal_eq(&new_value)
        {
            sig.value = new_value.clone();
            true
        } else {
            false
        };
        if diff {
            notify_data_redraw(self);
            self.entity_mut(entity).trigger(|e| OnChange {
                target: e,
                new_value,
            });
        }
    }
}

/// Wrapper struct for widget properties that can optionally bind to a [`Signal<T>`]
/// entity or [`SignalId<T>`], storing the initial value and the bound entity reference.
#[derive(Debug, Clone)]
pub struct BindableProp<T> {
    /// Initial / fallback value.
    pub value: T,
    /// Optional bound signal entity.
    pub signal: Option<Entity>,
}

impl<T> BindableProp<T> {
    /// Creates an unbound property with `value`.
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self {
            value,
            signal: None,
        }
    }

    /// Binds this property to an `Entity` or [`SignalId<T>`].
    #[must_use]
    pub fn bind(mut self, signal: impl Into<Entity>) -> Self {
        self.signal = Some(signal.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_id_is_copy_eight_bytes_and_nan_safe() {
        assert_eq!(
            core::mem::size_of::<SignalId<f32>>(),
            core::mem::size_of::<Entity>()
        );
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        let sig: SignalId<f32> = app.world_mut().spawn_signal(f32::NAN);
        let copy_sig = sig;
        assert_eq!(sig, copy_sig);

        let change_count = alloc::sync::Arc::new(core::sync::atomic::AtomicUsize::new(0));
        let counter_ref = alloc::sync::Arc::clone(&change_count);
        app.world_mut()
            .entity_mut(sig.entity())
            .observe(move |_: On<'_, '_, OnChange<f32>>| {
                counter_ref.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            });

        // NaN -> NaN must NOT fire OnChange.
        app.world_mut().set_signal_typed(sig, f32::NAN);
        assert_eq!(change_count.load(core::sync::atomic::Ordering::Relaxed), 0);

        // NaN -> 42.0 fires once; 42.0 -> 42.0 does not re-fire.
        app.world_mut().set_signal_typed(sig, 42.0);
        app.world_mut().set_signal_typed(sig, 42.0);
        assert_eq!(change_count.load(core::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(app.world().get_signal(sig), Some(&42.0));
    }

    #[test]
    fn test_prevent_infinite_loop() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        let sig_a = app.world_mut().spawn_signal(0_i32);
        let sig_b = app.world_mut().spawn_signal(0_i32);

        app.world_mut().commands().entity(sig_a.entity()).observe(
            move |trigger: On<'_, '_, OnChange<i32>>, mut commands: Commands<'_, '_>| {
                commands.set_signal_typed(sig_b, trigger.event().new_value);
            },
        );

        app.world_mut().commands().entity(sig_b.entity()).observe(
            move |trigger: On<'_, '_, OnChange<i32>>, mut commands: Commands<'_, '_>| {
                commands.set_signal_typed(sig_a, trigger.event().new_value);
            },
        );

        app.world_mut().commands().set_signal_typed(sig_a, 42);

        app.update();
        app.update();
        app.update();

        assert_eq!(app.world().get_signal(sig_a), Some(&42));
        assert_eq!(app.world().get_signal(sig_b), Some(&42));
    }
}
