use alloc::{string::String, vec::Vec};

use bevy::ecs::{entity::Entity, hierarchy::ChildSpawnerCommands};

use crate::environment::VutEnvironment;

/// The foundational trait for a declarative UI component.
pub trait Widget {
    /// Spawns the widget into the Bevy hierarchy and returns its Entity.
    /// Passes down the localized `VutEnvironment` cascading from parent wrappers.
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity;
}

/// A trait for recursively spawning a collection of `Widget`s.
/// This trait is blanket implemented for tuples of Widgets, allowing
/// declarative "JSX-style" component trees without `with_children` closures.
pub trait WidgetTuple {
    /// Entities type definition.
    type Entities;
    /// Spawn all.
    fn spawn_all(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
    ) -> Self::Entities;
    /// Spawn all track.
    fn spawn_all_track(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
        entities: &mut Vec<Entity>,
    );
}

// Implement for tuples of length 0 to 12
impl WidgetTuple for () {
    type Entities = ();
    fn spawn_all(self, _: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) {}
    fn spawn_all_track(
        self,
        _: &mut ChildSpawnerCommands<'_>,
        _: &VutEnvironment,
        _: &mut Vec<Entity>,
    ) {
    }
}

/// Cons component.
#[derive(Debug)]
pub struct Cons<H, T>(pub H, pub T);

/// Chains any two [`WidgetTuple`]s sequentially (used by `vut!` `For(...)` and `if`/`else` blocks).
#[derive(Debug)]
pub struct ChainTuple<A, B>(pub A, pub B);

impl<A: WidgetTuple, B: WidgetTuple> WidgetTuple for ChainTuple<A, B> {
    type Entities = (A::Entities, B::Entities);

    fn spawn_all(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
    ) -> Self::Entities {
        let a = self.0.spawn_all(parent, env);
        let b = self.1.spawn_all(parent, env);
        (a, b)
    }

    fn spawn_all_track(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
        entities: &mut Vec<Entity>,
    ) {
        self.0.spawn_all_track(parent, env, entities);
        self.1.spawn_all_track(parent, env, entities);
    }
}

/// Compile-time sum widget for heterogeneous `if cond { WidgetA } else { WidgetB }` inside `vut!`.
#[derive(Debug)]
pub enum EitherWidget<A, B> {
    /// True / primary widget branch.
    Left(A),
    /// False / fallback widget branch.
    Right(B),
}

impl<A: Widget, B: Widget> Widget for EitherWidget<A, B> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        match self {
            Self::Left(a) => a.spawn(parent, env),
            Self::Right(b) => b.spawn(parent, env),
        }
    }
}

/// Compile-time sum [`WidgetTuple`] for multi-child `if cond { ... } else { ... }` inside `vut!`.
#[derive(Debug)]
pub enum EitherTuple<A, B> {
    /// True / primary child tuple branch.
    Left(A),
    /// False / fallback child tuple branch.
    Right(B),
}

impl<A: WidgetTuple, B: WidgetTuple> WidgetTuple for EitherTuple<A, B> {
    type Entities = Vec<Entity>;

    fn spawn_all(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
    ) -> Self::Entities {
        let mut out = Vec::new();
        self.spawn_all_track(parent, env, &mut out);
        out
    }

    fn spawn_all_track(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
        entities: &mut Vec<Entity>,
    ) {
        match self {
            Self::Left(a) => a.spawn_all_track(parent, env, entities),
            Self::Right(b) => b.spawn_all_track(parent, env, entities),
        }
    }
}

/// Dynamic homogeneous list of widgets implementing [`WidgetTuple`] (powers `For(...)` inside `vut!`).
#[derive(Debug)]
pub struct WidgetVec<W>(pub Vec<W>);

impl<W: Widget> WidgetTuple for WidgetVec<W> {
    type Entities = Vec<Entity>;

    fn spawn_all(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
    ) -> Self::Entities {
        self.0.into_iter().map(|w| w.spawn(parent, env)).collect()
    }

    fn spawn_all_track(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
        entities: &mut Vec<Entity>,
    ) {
        for w in self.0 {
            entities.push(w.spawn(parent, env));
        }
    }
}

/// Convenience helper wrapping any iterator of widgets into a [`WidgetVec`] for `vut!`.
#[must_use]
pub fn for_each<I, W>(iter: I) -> WidgetVec<W>
where
    I: IntoIterator<Item = W>,
    W: Widget,
{
    WidgetVec(iter.into_iter().collect())
}

/// Nil component.
#[derive(Debug)]
pub struct Nil;

impl WidgetTuple for Nil {
    type Entities = ();
    fn spawn_all(self, _: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Self::Entities {}
    fn spawn_all_track(
        self,
        _: &mut ChildSpawnerCommands<'_>,
        _: &VutEnvironment,
        _: &mut Vec<Entity>,
    ) {
    }
}

impl<H: Widget, T: WidgetTuple> WidgetTuple for Cons<H, T> {
    type Entities = (Entity, T::Entities);

    fn spawn_all(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
    ) -> Self::Entities {
        let Self(h, t) = self;
        let e = h.spawn(parent, env);
        let t_e = t.spawn_all(parent, env);
        (e, t_e)
    }

    fn spawn_all_track(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
        entities: &mut Vec<Entity>,
    ) {
        let Self(h, t) = self;
        let e = h.spawn(parent, env);
        entities.push(e);
        t.spawn_all_track(parent, env, entities);
    }
}

// Implement Widget for native string literals
impl Widget for &str {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        crate::builder::Label::new(self.to_owned()).spawn(parent, env)
    }
}

impl Widget for String {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        crate::builder::Label::new(self).spawn(parent, env)
    }
}

impl<W: Widget> Widget for Box<W> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        (*self).spawn(parent, env)
    }
}

/// A zero-size widget that spawns a hidden, inert entity.
///
/// Used internally to implement [`If`](crate::conditionals::If) as
/// `IfElse<W, NilWidget>`, avoiding code duplication between the
/// single-branch and two-branch conditional widgets.
#[derive(Debug, Clone, Copy)]
pub struct NilWidget;

impl Widget for NilWidget {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        parent
            .spawn((
                bevy::prelude::Node {
                    display: bevy::prelude::Display::None,
                    ..Default::default()
                },
                bevy::prelude::Name::new("NilWidget"),
            ))
            .id()
    }
}

// Dynamic rendering for iterations
impl<W: Widget> WidgetTuple for Vec<W> {
    type Entities = Vec<Entity>;
    fn spawn_all(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
    ) -> Self::Entities {
        self.into_iter().map(|w| w.spawn(parent, env)).collect()
    }
    fn spawn_all_track(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
        entities: &mut Vec<Entity>,
    ) {
        for w in self {
            entities.push(w.spawn(parent, env));
        }
    }
}

// Conditional rendering
impl<W: Widget> WidgetTuple for Option<W> {
    type Entities = Option<Entity>;
    fn spawn_all(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
    ) -> Self::Entities {
        self.map(|w| w.spawn(parent, env))
    }
    fn spawn_all_track(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
        entities: &mut Vec<Entity>,
    ) {
        if let Some(w) = self {
            entities.push(w.spawn(parent, env));
        }
    }
}

/// Core Extension Trait that empowers ALL widgets with Bevy ECS integration.
/// This allows trailing method chaining directly on UI elements to slap components onto the spawned Entity.
pub trait WidgetExt: Widget + Sized {
    /// Inserts any arbitrary Bevy component or bundle onto the `Entity` generated by this widget.
    fn insert<B: bevy::prelude::Bundle>(self, bundle: B) -> InsertBundle<Self, B> {
        InsertBundle {
            widget: self,
            bundle,
        }
    }

    /// Injects a cascading value into the `VutEnvironment` for this widget and all of its descendants.
    fn env<T: 'static + Clone + Send + Sync>(self, value: T) -> WithEnvironment<Self, T> {
        WithEnvironment {
            widget: self,
            value,
        }
    }

    /// Mounts this widget as a full-screen root targeted at `camera` using `env`.
    ///
    /// Eliminates manual `UiTargetCamera` + `Node { width: 100%, height: 100% }` + `with_children`
    /// ceremony at scene setup boundaries.
    fn mount_on(
        self,
        commands: &mut bevy::prelude::Commands<'_, '_>,
        camera: Entity,
        env: &VutEnvironment,
    ) -> Entity {
        let mut root_child = Entity::PLACEHOLDER;
        commands
            .spawn((
                bevy::prelude::Node {
                    width: bevy::prelude::Val::Percent(100.0),
                    height: bevy::prelude::Val::Percent(100.0),
                    ..bevy::prelude::default()
                },
                bevy::ui::UiTargetCamera(camera),
            ))
            .with_children(|root| {
                root_child = self.spawn(root, env);
            });
        root_child
    }
}

/// Extension trait on Bevy [`Commands`](bevy::prelude::Commands) for one-line VUT UI mounting.
pub trait VutCommandsExt {
    /// Spawns `widget` into a full-viewport root targeted at `camera` with a default [`VutEnvironment`].
    fn spawn_ui<W: Widget>(&mut self, camera: Entity, widget: W) -> Entity;

    /// Spawns `widget` into a full-viewport root targeted at `camera` with an explicit [`VutEnvironment`].
    fn spawn_ui_with_env<W: Widget>(
        &mut self,
        camera: Entity,
        env: &VutEnvironment,
        widget: W,
    ) -> Entity;
}

impl VutCommandsExt for bevy::prelude::Commands<'_, '_> {
    fn spawn_ui<W: Widget>(&mut self, camera: Entity, widget: W) -> Entity {
        let env = VutEnvironment::default();
        widget.mount_on(self, camera, &env)
    }

    fn spawn_ui_with_env<W: Widget>(
        &mut self,
        camera: Entity,
        env: &VutEnvironment,
        widget: W,
    ) -> Entity {
        widget.mount_on(self, camera, env)
    }
}

// Any type that implements Widget gets these traits automatically!
impl<W: Widget> WidgetExt for W {}

/// Insert bundle component.
#[derive(bevy::prelude::Component)]
pub struct InsertBundle<W, B> {
    widget: W,
    bundle: B,
}

impl<W: core::fmt::Debug, B: core::fmt::Debug> core::fmt::Debug for InsertBundle<W, B> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("InsertBundle")
            .field("widget", &self.widget)
            .finish_non_exhaustive()
    }
}

impl<W: Widget, B: bevy::prelude::Bundle> Widget for InsertBundle<W, B> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let e = self.widget.spawn(parent, env);
        parent.commands().entity(e).insert(self.bundle);
        e
    }
}

/// With environment component.
pub struct WithEnvironment<W, T> {
    widget: W,
    value: T,
}

impl<W: core::fmt::Debug, T: core::fmt::Debug> core::fmt::Debug for WithEnvironment<W, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("WithEnvironment")
            .field("widget", &self.widget)
            .field("value", &self.value)
            .finish_non_exhaustive()
    }
}

impl<W: Widget, T: Clone + 'static + Send + Sync> Widget for WithEnvironment<W, T> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let nested_env = env.clone().set(self.value);
        self.widget.spawn(parent, &nested_env)
    }
}

impl<W: crate::style::HasModifier, B> crate::style::HasModifier for InsertBundle<W, B> {
    fn modifier_mut(&mut self) -> &mut crate::style::Modifier {
        self.widget.modifier_mut()
    }
}

impl<W: crate::style::HasModifier, T> crate::style::HasModifier for WithEnvironment<W, T> {
    fn modifier_mut(&mut self) -> &mut crate::style::Modifier {
        self.widget.modifier_mut()
    }
}

macro_rules! replace_with_entity {
    ($t:ident) => {
        Entity
    };
}

macro_rules! tuple_impl {
    ($(($T:ident, $v:ident))+) => {
        impl<$($T: WidgetTuple),+> WidgetTuple for ($($T,)+) {
            type Entities = ($(replace_with_entity!($T),)+);
            fn spawn_all(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Self::Entities {
                let mut entities = Vec::new();
                let ($($v,)+) = self;
                $(
                    $v.spawn_all_track(parent, env, &mut entities);
                )+
                // Return a dummy Entities — callers should use spawn_all_track for precise tracking.
                // The Entity tuple here is only meaningful when each element is a single Widget.
                let mut iter = entities.into_iter();
                ($(iter.next().unwrap_or_else(|| { core::hint::black_box(core::marker::PhantomData::<$T>); Entity::PLACEHOLDER }),)+)
            }
            fn spawn_all_track(
                self,
                parent: &mut ChildSpawnerCommands<'_>,
                env: &VutEnvironment,
                entities: &mut Vec<Entity>,
            ) {
                let ($($v,)+) = self;
                $(
                    $v.spawn_all_track(parent, env, entities);
                )+
            }
        }
    };
}
tuple_impl! { (A, a) }
tuple_impl! { (A, a) (B, b) }
tuple_impl! { (A, a) (B, b) (C, c) }
tuple_impl! { (A, a) (B, b) (C, c) (D, d) }
tuple_impl! { (A, a) (B, b) (C, c) (D, d) (E, e) }
tuple_impl! { (A, a) (B, b) (C, c) (D, d) (E, e) (F, f) }
tuple_impl! { (A, a) (B, b) (C, c) (D, d) (E, e) (F, f) (G, g) }
tuple_impl! { (A, a) (B, b) (C, c) (D, d) (E, e) (F, f) (G, g) (H, h) }
tuple_impl! { (A, a) (B, b) (C, c) (D, d) (E, e) (F, f) (G, g) (H, h) (I, i) }

// Blanket impl for single widgets
impl<W: Widget> WidgetTuple for W {
    type Entities = Entity;
    fn spawn_all(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
    ) -> Self::Entities {
        self.spawn(parent, env)
    }
    fn spawn_all_track(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        env: &VutEnvironment,
        entities: &mut Vec<Entity>,
    ) {
        entities.push(self.spawn(parent, env));
    }
}
