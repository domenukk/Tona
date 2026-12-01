//! Shared types and traits used across Tona UI crates.
//!
//! Provides `EntityCommandsExt`, application state definitions,
//! and common types shared by `tona` and `tonarack-vut`.

use bevy::{ecs::system::EntityCommands, prelude::EntityWorldMut};
use bevy_state::prelude::*;

/// Extension trait for `EntityCommands` to handle despawn warnings.
pub trait EntityCommandsExt {
    /// Queues a command that logs when an entity is despawned.
    fn queue_handled(
        &mut self,
        f: impl FnOnce(EntityWorldMut) + Send + Sync + 'static,
    ) -> &mut Self;

    /// Queues a command that silently ignores if an entity is despawned.
    fn queue_silenced(
        &mut self,
        f: impl FnOnce(EntityWorldMut) + Send + Sync + 'static,
    ) -> &mut Self;
}

impl EntityCommandsExt for EntityCommands<'_> {
    fn queue_handled(
        &mut self,
        f: impl FnOnce(EntityWorldMut) + Send + Sync + 'static,
    ) -> &mut Self {
        self.queue(f)
    }

    fn queue_silenced(
        &mut self,
        f: impl FnOnce(EntityWorldMut) + Send + Sync + 'static,
    ) -> &mut Self {
        let entity = self.id();
        self.commands()
            .queue(move |world: &mut bevy::ecs::world::World| {
                // NOLINT: queue_silenced intentionally no-ops on a despawned entity; get_entity_mut's Err means the entity no longer exists, which is this method's documented contract
                if let Ok(entity_mut) = world.get_entity_mut(entity) {
                    f(entity_mut);
                }
            });
        self
    }
}

/// Global game state.
#[derive(Clone, Copy, Default, Eq, PartialEq, Debug, Hash, States)]
pub enum GameState {
    #[default]
    /// Main menu state (unused currently).
    Menu,
    /// Active playing state.
    Playing,
}

#[cfg(test)]
mod tests {
    use bevy::{ecs::world::CommandQueue, prelude::*};

    use super::*;

    #[derive(Component, PartialEq, Debug)]
    struct Marker(u32);

    #[test]
    fn test_game_state_default() {
        assert_eq!(GameState::default(), GameState::Menu);
    }

    #[test]
    fn test_queue_silenced_when_entity_alive() {
        let mut world = World::new();
        let entity = world.spawn_empty().id();
        let mut queue = CommandQueue::default();

        {
            let mut commands = Commands::new(&mut queue, &world);
            commands
                .entity(entity)
                .queue_silenced(|mut em: EntityWorldMut| {
                    em.insert(Marker(42));
                });
        }
        queue.apply(&mut world);

        assert_eq!(world.get::<Marker>(entity), Some(&Marker(42)));
    }

    #[test]
    fn test_queue_silenced_when_entity_despawned() {
        let mut world = World::new();
        let entity = world.spawn_empty().id();
        let mut queue = CommandQueue::default();

        {
            let mut commands = Commands::new(&mut queue, &world);
            commands
                .entity(entity)
                .queue_silenced(|mut em: EntityWorldMut| {
                    em.insert(Marker(99));
                });
        }

        // Despawn entity before applying commands
        world.despawn(entity);
        // Applying commands must not panic and must safely no-op
        queue.apply(&mut world);
    }
}
