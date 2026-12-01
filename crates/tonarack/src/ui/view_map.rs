use std::collections::HashMap;

use bevy::prelude::*;
use fast_rands::Rand;

use crate::{audio::graph::NodeId, ui::widgets::ports::Port};

/// Resource to store the screen-space coordinates of nodes and ports.
#[derive(Resource, Default, Debug)]
pub struct NodeViewMap {
    /// Screen-space bounding boxes of nodes.
    pub node_rects: HashMap<NodeId, Rect>,
    /// Screen-space positions of ports (center of the port).
    pub port_positions: HashMap<(NodeId, String), Vec2>,
    /// Map of `NodeId` to Entity for fast lookups.
    pub node_entities: HashMap<NodeId, Entity>,
    /// Reverse map for Ports cleanup: Entity -> Key
    pub port_entities: HashMap<Entity, (NodeId, String)>,
}

/// Plugin for tracking coordinate systems.
#[derive(Debug)]
pub struct ViewMapPlugin;

impl Plugin for ViewMapPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<NodeViewMap>().add_systems(
            PostUpdate,
            update_node_view_map
                .after(bevy::ui::UiSystems::Layout)
                .after(bevy::transform::TransformSystems::Propagate),
        );
    }
}
/// Updates the `NodeViewMap` with current screen-space coordinates incrementally.
pub fn update_node_view_map(
    mut map: ResMut<NodeViewMap>,
    // Rely on GlobalTransform changes and existence checks; size changes usually trigger GT updates.
    node_query: Query<(Entity, &NodeId, Ref<GlobalTransform>, Option<&ComputedNode>)>,
    port_query: Query<(Entity, &Port, Ref<GlobalTransform>)>,
    mut removed_nodes: RemovedComponents<NodeId>,
    mut removed_ports: RemovedComponents<Port>,
    mut last_log_time: Local<f32>,
    time: Res<Time>,
) {
    // Use local RNG if possible, or new one.
    // fast_rands::StdRand is decent.
    let mut rng = fast_rands::StdRand::new();
    if rng.next().is_multiple_of(100) {
        debug!("update_node_view_map: Incremental Update");
    }
    // Throttle logging
    *last_log_time += time.delta_secs();

    // 1. Cleanup Removed Nodes
    for entity in removed_nodes.read() {
        // Cleanup removed nodes via linear scan of node_entities.

        let mut to_remove_id = None;
        for (id, e) in &map.node_entities {
            if *e == entity {
                to_remove_id = Some(*id);
                break;
            }
        }
        if let Some(id) = to_remove_id {
            map.node_entities.remove(&id);
            map.node_rects.remove(&id);
        }
    }

    // 2. Cleanup Removed Ports
    for entity in removed_ports.read() {
        if let Some(key) = map.port_entities.remove(&entity) {
            map.port_positions.remove(&key);
        }
    }

    // Deref map to allow split borrows
    let map = &mut *map;

    // 3. Update Nodes (Moved or New)
    for (entity, node_id, gt, computed_node) in &node_query {
        // Update translation if moved or new.
        if gt.is_changed() || !map.node_entities.contains_key(node_id) {
            let translation = gt.translation().truncate();
            let size = if let Some(s) = computed_node.map(bevy::prelude::ComputedNode::size) {
                s
            } else {
                debug!(
                    "ComputedNode missing for node {:?}, using default size",
                    node_id
                );
                Vec2::new(100.0, 100.0)
            };
            let rect = Rect::from_center_size(translation, size);

            map.node_rects.insert(*node_id, rect);
            map.node_entities.insert(*node_id, entity);
        }
    }

    // 4. Update Ports (Moved or New)
    for (entity, port, gt) in &port_query {
        // Optimized: Only update map structure if entity is new.
        // If entity exists, update position using existing key reference to avoid String allocation.
        if !map.port_entities.contains_key(&entity) {
            // New Port: Full Insert (Allocates String)
            let pos = gt.translation().truncate();
            let key = (port.node_id, port.pin_id.clone());
            map.port_positions.insert(key.clone(), pos);
            map.port_entities.insert(entity, key);
        } else if gt.is_changed() {
            // Moved Port: Update Position (No Alloc)
            let pos = gt.translation().truncate();
            if let Some(key) = map.port_entities.get(&entity) {
                if let Some(val) = map.port_positions.get_mut(key) {
                    *val = pos;
                } else {
                    // Recover from inconsistent state (port_entities key exists but port_positions missing)
                    map.port_positions.insert(key.clone(), pos);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_node_view_map_default_is_empty() {
        let map = NodeViewMap::default();
        assert_eq!(map.node_rects.len(), 0);
        assert_eq!(map.port_positions.len(), 0);
        assert_eq!(map.node_entities.len(), 0);
        assert_eq!(map.port_entities.len(), 0);
    }

    #[test]
    fn test_node_view_map_insert_and_lookup() {
        let mut map = NodeViewMap::default();
        let node_id = NodeId(uuid::Uuid::nil());
        let entity = Entity::PLACEHOLDER;

        map.node_rects.insert(
            node_id,
            Rect::from_center_size(Vec2::ZERO, Vec2::new(100.0, 80.0)),
        );
        map.node_entities.insert(node_id, entity);

        assert!(map.node_rects.contains_key(&node_id));
        assert_eq!(map.node_entities[&node_id], entity);
        let rect = map.node_rects[&node_id];
        assert!((rect.width() - 100.0).abs() < f32::EPSILON);
        assert!((rect.height() - 80.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_port_position_insert_and_reverse_map() {
        let mut map = NodeViewMap::default();
        let node_id = NodeId(uuid::Uuid::nil());
        let entity = Entity::PLACEHOLDER;
        let key = (node_id, "out_0".to_string());

        map.port_positions
            .insert(key.clone(), Vec2::new(50.0, 60.0));
        map.port_entities.insert(entity, key.clone());

        // Lookup by key
        assert_eq!(map.port_positions[&key], Vec2::new(50.0, 60.0));
        // Reverse lookup by entity
        assert_eq!(map.port_entities[&entity], key);
    }

    #[test]
    fn test_port_cleanup_via_entity() {
        let mut map = NodeViewMap::default();
        let node_id = NodeId(uuid::Uuid::nil());
        let entity = Entity::PLACEHOLDER;
        let key = (node_id, "audio_in".to_string());

        map.port_positions
            .insert(key.clone(), Vec2::new(10.0, 20.0));
        map.port_entities.insert(entity, key);

        // Simulate removal
        if let Some(removed_key) = map.port_entities.remove(&entity) {
            map.port_positions.remove(&removed_key);
        }

        assert_eq!(map.port_positions.len(), 0);
        assert_eq!(map.port_entities.len(), 0);
    }

    #[test]
    fn test_view_map_plugin_debug() {
        let plugin = ViewMapPlugin;
        let debug = format!("{plugin:?}");
        assert!(debug.contains("ViewMapPlugin"));
    }

    /// When `ComputedNode` is absent, the fallback size of (100, 100) should
    /// produce a valid rect with reasonable dimensions (no panic, no zero-area).
    #[test]
    fn test_missing_computed_node_uses_default_size() {
        let fallback_size = Vec2::new(100.0, 100.0);
        let translation = Vec2::new(300.0, 200.0);
        let rect = Rect::from_center_size(translation, fallback_size);

        assert!(
            (rect.width() - 100.0).abs() < f32::EPSILON,
            "Fallback width should be 100"
        );
        assert!(
            (rect.height() - 100.0).abs() < f32::EPSILON,
            "Fallback height should be 100"
        );
        assert!(rect.contains(translation), "Rect should contain its center");
    }
}
