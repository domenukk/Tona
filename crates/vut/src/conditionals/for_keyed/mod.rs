//! O(N) keyed list reconciliation widget ([`ForKeyed`]) driven by `Signal<Vec<T>>`.
//!
//! Preserves existing child entities across insertions, removals, and reorderings — only spawning
//! entities for newly introduced keys and despawning removed keys without tearing down unchanged rows.

use alloc::sync::Arc;
use core::hash::Hash;

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use crate::{
    environment::VutEnvironment,
    signals::{OnChange, Signal},
    widget::Widget,
};

#[derive(Component)]
struct KeyedListState<K: Eq + Hash + Send + Sync + 'static> {
    key_to_entity: HashMap<K, Entity>,
    order: Vec<K>,
}

/// O(N) keyed reactive list widget reconciling a `Signal<Vec<T>>` source into child UI entities.
///
/// Unchanged keys retain their exact Bevy [`Entity`] IDs, component state, focus, and animations
/// across insertions, removals, and reorderings.
pub struct ForKeyed<K, T, FKey, FView, W>
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
    T: Clone + PartialEq + Send + Sync + 'static,
    FKey: Fn(&T) -> K + Send + Sync + 'static,
    FView: Fn(&T) -> W + Send + Sync + 'static,
    W: Widget,
{
    source: Entity,
    key_fn: Arc<FKey>,
    view_fn: Arc<FView>,
    _marker: core::marker::PhantomData<(K, T, W)>,
}

impl<K, T, FKey, FView, W> core::fmt::Debug for ForKeyed<K, T, FKey, FView, W>
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
    T: Clone + PartialEq + Send + Sync + 'static,
    FKey: Fn(&T) -> K + Send + Sync + 'static,
    FView: Fn(&T) -> W + Send + Sync + 'static,
    W: Widget,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ForKeyed")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

impl<K, T, FKey, FView, W> ForKeyed<K, T, FKey, FView, W>
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
    T: Clone + PartialEq + Send + Sync + 'static,
    FKey: Fn(&T) -> K + Send + Sync + 'static,
    FView: Fn(&T) -> W + Send + Sync + 'static,
    W: Widget,
{
    /// Creates an O(N) keyed reactive list bound to `source` (`Entity` or `SignalId<Vec<T>>`).
    #[must_use]
    pub fn new(source: impl Into<Entity>, key_fn: FKey, view_fn: FView) -> Self {
        Self {
            source: source.into(),
            key_fn: Arc::new(key_fn),
            view_fn: Arc::new(view_fn),
            _marker: core::marker::PhantomData,
        }
    }
}

fn reconcile_keyed_list<K, T, FKey, FView, W>(
    world: &mut World,
    container: Entity,
    items: &[T],
    key_fn: &FKey,
    view_fn: &FView,
    env: &VutEnvironment,
) where
    K: Eq + Hash + Clone + Send + Sync + 'static,
    T: Clone + PartialEq + Send + Sync + 'static,
    FKey: Fn(&T) -> K + Send + Sync + 'static,
    FView: Fn(&T) -> W + Send + Sync + 'static,
    W: Widget,
{
    let Ok(mut container_ref) = world.get_entity_mut(container) else {
        return;
    };
    let Some(mut state) = container_ref.take::<KeyedListState<K>>() else {
        return;
    };

    let mut next_order = Vec::with_capacity(items.len());
    let mut next_keys: HashSet<K> = HashSet::with_capacity(items.len());
    let mut desired_entities: Vec<Entity> = Vec::with_capacity(items.len());

    // 1. Identify desired keys and spawn strictly missing keys in O(N).
    for item in items {
        let key = key_fn(item);
        if !next_keys.insert(key.clone()) {
            // Skip duplicate keys in the same snapshot deterministically.
            continue;
        }
        next_order.push(key.clone());
        if let Some(&existing) = state.key_to_entity.get(&key)
            && world.get_entity(existing).is_ok()
        {
            desired_entities.push(existing);
        } else {
            let widget = view_fn(item);
            let mut spawned = Entity::PLACEHOLDER;
            world.commands().entity(container).with_children(|p| {
                spawned = widget.spawn(p, env);
            });
            world.flush();
            state.key_to_entity.insert(key, spawned);
            desired_entities.push(spawned);
        }
    }

    // 2. Despawn keys removed from the list in O(N).
    let mut removed_keys = Vec::new();
    for old_key in &state.order {
        if !next_keys.contains(old_key) {
            removed_keys.push(old_key.clone());
        }
    }
    for key in removed_keys {
        if let Some(ent) = state.key_to_entity.remove(&key)
            && world.get_entity(ent).is_ok()
        {
            world.despawn(ent);
        }
    }

    // 3. Reorder surviving/new children in O(N) only if order actually differs.
    let order_matches = world
        .get::<Children>(container)
        .is_some_and(|ch| ch.iter().eq(desired_entities.iter().copied()));
    if !order_matches && !desired_entities.is_empty() {
        world
            .entity_mut(container)
            .replace_children(&desired_entities);
    }

    state.order = next_order;
    match world.get_entity_mut(container) {
        Ok(mut ent_mut) => {
            ent_mut.insert(state);
        }
        Err(err) => {
            tracing::debug!(
                ?container,
                ?err,
                "ForKeyed container despawned during reconcile"
            );
        }
    }
}

impl<K, T, FKey, FView, W> Widget for ForKeyed<K, T, FKey, FView, W>
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
    T: Clone + PartialEq + Send + Sync + 'static,
    FKey: Fn(&T) -> K + Send + Sync + 'static,
    FView: Fn(&T) -> W + Send + Sync + 'static,
    W: Widget,
{
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let container = parent
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                KeyedListState::<K> {
                    key_to_entity: HashMap::default(),
                    order: Vec::new(),
                },
                Name::new("ForKeyed"),
            ))
            .id();

        let source = self.source;
        let key_init = Arc::clone(&self.key_fn);
        let view_init = Arc::clone(&self.view_fn);
        let env_init = env.clone();

        // Frame-0 initial hydration from current Signal<Vec<T>> value.
        parent.commands().queue(move |world: &mut World| {
            let initial_items = world
                .get::<Signal<Vec<T>>>(source)
                .map_or_else(Vec::new, |s| s.value.clone());
            reconcile_keyed_list(
                world,
                container,
                &initial_items,
                key_init.as_ref(),
                view_init.as_ref(),
                &env_init,
            );
        });

        let key_obs = self.key_fn;
        let view_obs = self.view_fn;
        let env_obs = env.clone();
        crate::signals::SignalCommandsExt::observe_signal_scoped(
            &mut parent.commands(),
            source,
            container,
            move |trigger: On<'_, '_, OnChange<Vec<T>>>, mut cmds: Commands<'_, '_>| {
                let items = trigger.new_value.clone();
                let kf = Arc::clone(&key_obs);
                let vf = Arc::clone(&view_obs);
                let e_clone = env_obs.clone();
                cmds.queue(move |world: &mut World| {
                    reconcile_keyed_list(
                        world,
                        container,
                        &items,
                        kf.as_ref(),
                        vf.as_ref(),
                        &e_clone,
                    );
                });
            },
        );

        container
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        builder::Label,
        signals::{SignalCommandsExt, SignalWorldExt},
    };

    #[test]
    fn for_keyed_reuses_entities_across_reorders_insertions_and_removals() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        let list_sig = app.world_mut().spawn_signal(vec![1_u32, 2, 3]);
        let env = VutEnvironment::new();
        let root = app.world_mut().spawn(Node::default()).id();
        let mut list_container = Entity::PLACEHOLDER;

        app.world_mut().commands().entity(root).with_children(|p| {
            list_container = ForKeyed::new(
                list_sig,
                |id: &u32| *id,
                |id: &u32| Label::new(format!("Item {id}")),
            )
            .spawn(p, &env);
        });
        app.update();

        let initial_children: Vec<Entity> = app
            .world()
            .get::<Children>(list_container)
            .expect("children")
            .iter()
            .collect();
        assert_eq!(initial_children.len(), 3);
        let ent_1 = initial_children[0];
        let ent_2 = initial_children[1];
        let ent_3 = initial_children[2];

        // Reorder [3, 1, 4]: ent_3 & ent_1 MUST keep their exact Entity IDs, ent_2 despawned, 4 spawned!
        app.world_mut()
            .commands()
            .set_signal(list_sig, vec![3_u32, 1, 4]);
        app.update();
        app.update();

        let next_children: Vec<Entity> = app
            .world()
            .get::<Children>(list_container)
            .expect("reordered children")
            .iter()
            .collect();
        assert_eq!(next_children.len(), 3);
        assert_eq!(
            next_children[0], ent_3,
            "key 3 must reuse its existing Entity"
        );
        assert_eq!(
            next_children[1], ent_1,
            "key 1 must reuse its existing Entity"
        );
        assert_ne!(
            next_children[2], ent_2,
            "key 4 must be a newly spawned Entity"
        );
        assert!(
            app.world().get_entity(ent_2).is_err(),
            "removed key 2 must be despawned"
        );
    }
}
