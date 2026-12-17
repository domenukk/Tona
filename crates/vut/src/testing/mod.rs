// A test harness for headless VUT widget testing.
// Encapsulates common setup, widget spawning, interaction simulation, and assertions.

use bevy::prelude::*;
use bevy_picking::pointer::{self, PointerId};

use crate::{environment::VutEnvironment, signals::Signal, widget::Widget};

/// A test harness for headless VUT widget testing.
///
/// Encapsulates common setup, widget spawning, interaction simulation, and assertions.
/// Integration tests create one of these, spawn widgets into it, and verify state.
#[derive(Debug)]
pub struct VutTestHarness {
    /// The underlying Bevy `App` instance running headlessly.
    pub app: App,
}

impl Default for VutTestHarness {
    fn default() -> Self {
        Self::new()
    }
}

/// Bounded worker thread count for headless [`VutTestHarness`] Bevy apps.
const TEST_TASK_POOL_THREADS: usize = 2;

impl VutTestHarness {
    /// Create a new headless test app with the `VutPlugin` and persistence registered.
    #[must_use]
    pub fn new() -> Self {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins.set(TaskPoolPlugin {
            task_pool_options: TaskPoolOptions::with_num_threads(TEST_TASK_POOL_THREADS),
        }));
        app.add_plugins(crate::persistence::VutPersistencePlugin);
        Self { app }
    }

    /// Create a new test app with the **full** `VutPlugin` (all sub-plugins).
    #[must_use]
    pub fn new_full() -> Self {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins.set(TaskPoolPlugin {
            task_pool_options: TaskPoolOptions::with_num_threads(TEST_TASK_POOL_THREADS),
        }));
        app.add_plugins(bevy::input::InputPlugin);
        app.init_resource::<Assets<Image>>();
        app.add_plugins(crate::VutPlugin);
        Self { app }
    }

    /// Create a [`Signal<T>`] entity with the given initial value.
    pub fn create_signal<T: PartialEq + Clone + Send + Sync + 'static>(
        &mut self,
        initial: T,
    ) -> Entity {
        self.app.world_mut().spawn(Signal::new(initial)).id()
    }

    /// Spawn a widget tree under a fresh root entity and return the widget entity.
    ///
    /// Internally creates a root `Node` entity, attaches the widget as a child,
    /// and flushes commands.
    pub fn spawn<W: Widget>(&mut self, widget: W) -> Entity {
        let root = self
            .app
            .world_mut()
            .spawn((Node::default(), Name::new("TestRoot")))
            .id();

        let env = VutEnvironment::default();
        let mut widget_entity = Entity::PLACEHOLDER;

        self.app
            .world_mut()
            .commands()
            .entity(root)
            .with_children(|p| {
                widget_entity = widget.spawn(p, &env);
            });

        self.app.world_mut().flush();
        widget_entity
    }

    /// Spawn a widget with a custom `VutEnvironment`.
    pub fn spawn_with_env<W: Widget>(&mut self, widget: W, env: &VutEnvironment) -> Entity {
        let root = self
            .app
            .world_mut()
            .spawn((Node::default(), Name::new("TestRoot")))
            .id();

        let mut widget_entity = Entity::PLACEHOLDER;

        self.app
            .world_mut()
            .commands()
            .entity(root)
            .with_children(|p| {
                widget_entity = widget.spawn(p, env);
            });

        self.app.world_mut().flush();
        widget_entity
    }

    /// Advance the app by `frames` ticks (calls `app.update()` that many times).
    pub fn tick(&mut self, frames: usize) {
        for _ in 0..frames {
            self.app.update();
        }
    }

    /// Read a signal value. Returns `None` if the entity doesn't have `Signal<T>`.
    #[must_use]
    pub fn signal_value<T: PartialEq + Clone + Send + Sync + 'static>(
        &self,
        entity: Entity,
    ) -> Option<T> {
        self.app
            .world()
            .get::<Signal<T>>(entity)
            .map(|s| s.value.clone())
    }

    /// Set a signal value using the deduplicating `set_signal` command.
    pub fn set_signal<T: PartialEq + Clone + Send + Sync + 'static>(
        &mut self,
        entity: Entity,
        value: T,
    ) {
        use crate::signals::SignalCommandsExt;
        self.app.world_mut().commands().set_signal(entity, value);
        self.app.world_mut().flush();
    }
}

fn primary_pointer_location() -> pointer::Location {
    let target = bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
        .normalize(Some(Entity::PLACEHOLDER))
        .unwrap_or(bevy_camera::NormalizedRenderTarget::None {
            width: 1,
            height: 1,
        });
    pointer::Location {
        target,
        position: Vec2::ZERO,
    }
}

impl VutTestHarness {
    /// Simulate a drag interaction on the given entity.
    pub fn simulate_drag(&mut self, entity: Entity, delta: Vec2) {
        self.app
            .world_mut()
            .entity_mut(entity)
            .trigger(|e| PointerDrag {
                entity: e,
                pointer: Pointer::new(PointerId::Mouse, primary_pointer_location()),
                button: PointerButton::Primary,
                distance: delta.abs(),
                delta,
            });
        self.app.world_mut().flush();
    }

    /// Simulate a drag start interaction on the given entity.
    pub fn simulate_drag_start(&mut self, entity: Entity) {
        self.app
            .world_mut()
            .entity_mut(entity)
            .trigger(|e| PointerDragStart {
                entity: e,
                pointer: Pointer::new(PointerId::Mouse, primary_pointer_location()),
                button: PointerButton::Primary,
                hit: bevy_picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
            });
        self.app.world_mut().flush();
    }

    /// Simulate a drag end interaction on the given entity.
    pub fn simulate_drag_end(&mut self, entity: Entity) {
        self.app
            .world_mut()
            .entity_mut(entity)
            .trigger(|e| PointerDragEnd {
                entity: e,
                pointer: Pointer::new(PointerId::Mouse, primary_pointer_location()),
                button: PointerButton::Primary,
                distance: Vec2::ZERO,
            });
        self.app.world_mut().flush();
    }

    /// Simulate a pointer click on the given entity.
    pub fn simulate_click(&mut self, entity: Entity) {
        self.app
            .world_mut()
            .entity_mut(entity)
            .trigger(|e| PointerClick {
                entity: e,
                pointer: Pointer::new(PointerId::Mouse, primary_pointer_location()),
                button: PointerButton::Primary,
                count: 1,
                hit: bevy_picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
                duration: core::time::Duration::from_millis(50),
            });
        self.app.world_mut().flush();
    }

    /// Simulate a pointer right click on the given entity.
    pub fn simulate_right_click(&mut self, entity: Entity) {
        self.app
            .world_mut()
            .entity_mut(entity)
            .trigger(|e| PointerClick {
                entity: e,
                pointer: Pointer::new(PointerId::Mouse, primary_pointer_location()),
                button: PointerButton::Secondary,
                count: 1,
                hit: bevy_picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
                duration: core::time::Duration::from_millis(50),
            });
        self.app.world_mut().flush();
    }

    /// Check whether an entity exists and has `Display::Flex` (i.e. is visible in layout).
    #[must_use]
    pub fn is_visible(&self, entity: Entity) -> bool {
        self.app
            .world()
            .get::<Node>(entity)
            .is_some_and(|n| n.display != Display::None)
    }

    /// Count entities with a specific component.
    pub fn count<T: Component>(&mut self) -> usize {
        let mut query = self.app.world_mut().query::<&T>();
        query.iter(self.app.world()).count()
    }

    /// Get all entities that have a specific component.
    pub fn query_entities<T: Component>(&mut self) -> Vec<Entity> {
        let mut query = self.app.world_mut().query_filtered::<Entity, With<T>>();
        query.iter(self.app.world()).collect()
    }

    /// Get a component reference from an entity (panics if missing).
    ///
    /// # Panics
    ///
    /// Panics if the entity does not have component `T`.
    #[must_use]
    pub fn get<T: Component>(&self, entity: Entity) -> &T {
        assert!(
            self.app.world().get::<T>(entity).is_some(),
            "Entity {entity:?} does not have component {}",
            core::any::type_name::<T>()
        );
        self.app.world().entity(entity).components::<&T>()
    }

    /// Check if an entity has a component.
    #[must_use]
    pub fn has<T: Component>(&self, entity: Entity) -> bool {
        self.app.world().get::<T>(entity).is_some()
    }

    /// Get the children of an entity, if any.
    #[must_use]
    pub fn children(&self, entity: Entity) -> Option<&Children> {
        self.app.world().get::<Children>(entity)
    }

    /// Finds the first entity whose [`Text`] component equals or contains `needle`.
    #[must_use]
    pub fn find_by_text(&mut self, needle: &str) -> Option<Entity> {
        let mut q = self.app.world_mut().query::<(Entity, &Text)>();
        q.iter(self.app.world())
            .find(|(_, t)| t.0.as_str() == needle || t.0.contains(needle))
            .map(|(e, _)| e)
    }
}
