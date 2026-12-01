use bevy::{prelude::*, ui::ComputedNode};

use crate::{audio::graph::NodeId, core::state::TonaRackState};

/// Physics state for playfulness (spring-back behavior).
#[derive(Component, Debug, Reflect)]
pub struct NodePhysics {
    /// The "intended" position of the node (where the user dragged it or where it was loaded).
    /// This acts as the anchor for the spring force.
    pub target_position: Vec2,
    /// The actual visual position of the node.
    pub current_position: Vec2,
    /// Current velocity.
    pub velocity: Vec2,
    /// Mass of the node (higher = heavier/slower acceleration).
    pub mass: f32,
    /// Spring stiffness (higher = stronger pull to target).
    pub stiffness: f32,
    /// Damping factor (higher = less oscillation, more "sludge").
    pub damping: f32,
    /// Repulsion radius (how close other nodes can get before pushed away).
    pub radius: f32,
}

impl Default for NodePhysics {
    fn default() -> Self {
        Self {
            target_position: Vec2::ZERO,
            current_position: Vec2::ZERO,
            velocity: Vec2::ZERO,
            mass: DEFAULT_MASS,
            stiffness: DEFAULT_STIFFNESS,
            damping: DEFAULT_DAMPING,
            radius: DEFAULT_RADIUS,
        }
    }
}

/// Default physics mass.
const DEFAULT_MASS: f32 = 1.0;
/// Default spring stiffness for crisp separation.
const DEFAULT_STIFFNESS: f32 = 26.0;
/// Default critically damped drag coefficient.
const DEFAULT_DAMPING: f32 = 10.5;
/// Default fallback repulsion radius.
const DEFAULT_RADIUS: f32 = 40.0;
/// Maximum integration timestep per frame.
const MAX_PHYSICS_DT_SECS: f32 = 0.05;

/// Plugin handling physics updates for UI nodes.
#[derive(Debug)]
pub struct PhysicsPlugin;

impl Plugin for PhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<NodePhysics>()
            .add_systems(Update, apply_node_physics);
    }
}

#[derive(Debug)]
struct PhysicsNodeData {
    entity: Entity,
    /// The node's target anchor position (where it wants to rest).
    target: Vec2,
    size: Vec2,
    radius: f32,
    /// True when the node is expanded/selected or actively being dragged by the user,
    /// so it stays anchored under the cursor while propelling neighboring nodes away.
    is_pinned: bool,
}

/// System query for integrating physics and updating UI `Node` style.
type PhysicsQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut NodePhysics,
        &'static mut Node,
        Option<Ref<'static, ComputedNode>>,
        Option<&'static NodeId>,
        Option<Ref<'static, crate::ui::widgets::expansion::NodeExpansion>>,
    ),
>;

/// Reusable scratch buffers and settled-state tracking for zero-allocation physics integration.
#[derive(Debug, Default)]
pub struct PhysicsBuffers {
    nodes_data: Vec<PhysicsNodeData>,
    /// Per-node positional separation applied to the target anchor.
    separations: Vec<Vec2>,
    /// Reusable scratch buffer for node centers during Gauss-Seidel relaxation.
    centers: Vec<Vec2>,
    /// True when the previous frame finished with zero velocity and zero overlap.
    was_settled: bool,
    /// Node count observed on the last settled frame.
    last_node_count: usize,
    /// Dragged node entity observed on the last settled frame.
    last_dragging_node: Option<Entity>,
}

/// Threshold below which velocity is considered settled.
const VELOCITY_SETTLED_THRESHOLD: f32 = 2.0;
/// Hard stop threshold for micro-movements.
const VELOCITY_STOP_THRESHOLD: f32 = 0.0001;
/// Squared force below which a near-stopped node snaps to target.
const FORCE_STOP_SQ_THRESHOLD: f32 = 10.0;
/// Squared displacement below which a low-velocity node snaps to target.
const SNAP_DISPLACEMENT_SQ: f32 = 0.04;
/// Squared displacement above which a node is considered actively moving.
const ACTIVE_DISPLACEMENT_SQ: f32 = 1.0;
/// Fraction of target separation immediately applied to visual position.
const IMMEDIATE_SEPARATION_BLEND: f32 = 0.55;
/// Minimum UI position change to trigger layout update.
const UI_UPDATE_THRESHOLD: f32 = 0.5;
/// Squared distance threshold before syncing settled position back to `TonaRackState`.
const STATE_SYNC_DIST_SQ: f32 = 0.1;
/// Default node dimension when `ComputedNode` is unavailable.
const DEFAULT_NODE_DIMENSION: f32 = 100.0;
/// Fallback node mass when `NodePhysics::mass` is non-positive or non-finite.
const DEFAULT_NODE_MASS: f32 = 1.0;
/// Maximum collapsed footprint used for physics separation when a collapsed node
/// reports an uncollapsed initial-frame layout spike exceeding [`COLLAPSED_SPIKE_THRESHOLD`].
const COLLAPSED_NODE_MAX_EXTENT: Vec2 = Vec2::new(220.0, 150.0);
/// Size threshold above which a collapsed node's reported size is treated as an
/// uncollapsed initial-frame spike rather than a legitimate wide/tall collapsed module
/// (`Universal Sequencer` 8-row, `Poly Synth`, `Clip Launcher`, multi-lane `Mixer`).
const COLLAPSED_SPIKE_THRESHOLD: Vec2 = Vec2::new(560.0, 620.0);
/// Extra gap kept between neighbouring nodes, in pixels.
const NODE_SEPARATION_PADDING: f32 = 30.0;
/// Maximum Gauss-Seidel sweeps per frame used to resolve node overlaps.
const SEPARATION_MAX_ITERATIONS: usize = 16;
/// Coincident-center epsilon for deterministic overlap tie-breaking.
const COINCIDENT_CENTER_SQ_EPS: f32 = 0.0001;
/// Base deterministic offset applied to break exact center coincidence.
const TIE_BREAK_BASE_PX: f32 = 0.01;
/// Per-index increment applied to horizontal tie-breaking.
const TIE_BREAK_INDEX_STEP_PX: f32 = 0.001;

/// System to integrate physics (spring-back) for nodes while skipping `O(N^2)` pairs when settled.
pub fn apply_node_physics(
    mut query: PhysicsQuery,
    mut state: ResMut<TonaRackState>,
    interaction_state: Option<Res<crate::ui::interaction::InteractionState>>,
    time: Res<Time>,
    mut buffers: Local<PhysicsBuffers>,
) {
    let dt = time.delta_secs().clamp(0.0, MAX_PHYSICS_DT_SECS);
    let dragging_node = interaction_state.as_ref().and_then(|is| is.dragging_node);

    let buffers = &mut *buffers;
    if buffers.was_settled
        && dragging_node == buffers.last_dragging_node
        && is_graph_clean_and_settled(&mut query, buffers.last_node_count)
    {
        return;
    }

    gather_node_data(&query, &mut buffers.nodes_data, dragging_node);
    let node_count = buffers.nodes_data.len();
    calculate_separations(
        &buffers.nodes_data,
        &mut buffers.separations,
        &mut buffers.centers,
    );
    let has_overlap = buffers.separations.iter().any(|s| *s != Vec2::ZERO);

    if !has_overlap && !any_node_active(&query) {
        buffers.was_settled = true;
        buffers.last_node_count = node_count;
        buffers.last_dragging_node = dragging_node;
        return;
    }

    buffers.was_settled = false;
    apply_separations(&mut query, &buffers.nodes_data, &buffers.separations);
    let all_settled = apply_spring_and_movement(&mut query, dt);

    buffers.was_settled = all_settled;
    buffers.last_node_count = node_count;
    buffers.last_dragging_node = dragging_node;
    if all_settled {
        sync_settled_positions(&query, &mut state);
    }
}

/// Fast `O(N)` dirty check verifying no node physics, computed size, expansion state, or count
/// changed since the last settled frame.
fn is_graph_clean_and_settled(query: &mut PhysicsQuery, expected_count: usize) -> bool {
    let mut count = 0usize;
    for (_, phys, _, computed, _, expansion) in query.iter_mut() {
        count += 1;
        if phys.is_changed()
            || computed.as_ref().is_some_and(DetectChanges::is_changed)
            || expansion.as_ref().is_some_and(DetectChanges::is_changed)
            || phys.velocity.length_squared() > VELOCITY_STOP_THRESHOLD
            || (phys.target_position - phys.current_position).length_squared()
                > ACTIVE_DISPLACEMENT_SQ
        {
            return false;
        }
    }
    count == expected_count
}

/// Returns true if any node has significant velocity or displacement.
fn any_node_active(query: &PhysicsQuery) -> bool {
    query.iter().any(|(_, phys, _, _, _, _)| {
        phys.velocity.length_squared() > VELOCITY_STOP_THRESHOLD
            || (phys.target_position - phys.current_position).length_squared()
                > ACTIVE_DISPLACEMENT_SQ
    })
}

/// Collects target position, size, and radius data from all physics nodes.
fn gather_node_data(
    query: &PhysicsQuery,
    nodes_data: &mut Vec<PhysicsNodeData>,
    dragging_node: Option<Entity>,
) {
    nodes_data.clear();
    for (entity, phys, node, computed, _, expansion) in query.iter() {
        let raw_size = if let Some(c) = computed {
            c.size() * c.inverse_scale_factor
        } else {
            let w = if let Val::Px(w) = node.width {
                w
            } else {
                DEFAULT_NODE_DIMENSION
            };
            let h = if let Val::Px(h) = node.height {
                h
            } else {
                DEFAULT_NODE_DIMENSION
            };
            Vec2::new(w, h)
        };
        let is_expanded = expansion.as_ref().is_some_and(|exp| {
            exp.target_expanded && !exp.hovered_with_wire && !exp.show_ports_for_wiring
        });
        let is_pinned = is_expanded || dragging_node == Some(entity);
        let anchor = if dragging_node == Some(entity) {
            phys.current_position
        } else {
            phys.target_position
        };
        let size = if !is_expanded
            && (raw_size.x > COLLAPSED_SPIKE_THRESHOLD.x
                || raw_size.y > COLLAPSED_SPIKE_THRESHOLD.y)
        {
            raw_size.min(COLLAPSED_NODE_MAX_EXTENT)
        } else {
            raw_size
        };

        nodes_data.push(PhysicsNodeData {
            entity,
            target: anchor,
            size,
            radius: phys.radius,
            is_pinned,
        });
    }
}

/// Applies pre-computed positional separation to node target anchors so overlapping nodes drift
/// apart cleanly without oscillating.
fn apply_separations(
    query: &mut PhysicsQuery,
    nodes_data: &[PhysicsNodeData],
    separations: &[Vec2],
) {
    for (i, sep) in separations.iter().enumerate() {
        if *sep == Vec2::ZERO {
            continue;
        }
        if let Ok((_, mut phys, mut node, _, _, _)) = query.get_mut(nodes_data[i].entity) {
            phys.target_position += *sep;
            phys.current_position += *sep * IMMEDIATE_SEPARATION_BLEND;
            update_node_style(&mut node, &phys);
        }
    }
}

/// Applies spring forces, damping, and updates node positions. Returns true if all settled.
fn apply_spring_and_movement(query: &mut PhysicsQuery, dt: f32) -> bool {
    let mut all_settled = true;
    for (_, mut phys, mut node, _, _, _) in query.iter_mut() {
        let diff = phys.target_position - phys.current_position;
        if diff == Vec2::ZERO && phys.velocity == Vec2::ZERO {
            update_node_style(&mut node, &phys);
            continue;
        }

        let spring_force = diff * phys.stiffness;
        let damping_force = -phys.velocity * phys.damping;
        let force = spring_force + damping_force;
        let m = if phys.mass <= f32::EPSILON || !phys.mass.is_finite() {
            DEFAULT_NODE_MASS
        } else {
            phys.mass
        };

        phys.velocity += (force / m) * dt;

        if (phys.velocity.length_squared() < VELOCITY_STOP_THRESHOLD * VELOCITY_STOP_THRESHOLD
            && force.length_squared() < FORCE_STOP_SQ_THRESHOLD)
            || (diff.length_squared() < SNAP_DISPLACEMENT_SQ
                && phys.velocity.length_squared() < ACTIVE_DISPLACEMENT_SQ)
        {
            phys.current_position = phys.target_position;
            phys.velocity = Vec2::ZERO;
        } else {
            all_settled = false;
        }

        let v = phys.velocity;
        if v != Vec2::ZERO {
            phys.current_position += v * dt;
        }

        update_node_style(&mut node, &phys);

        if v.length_squared() > VELOCITY_SETTLED_THRESHOLD * VELOCITY_SETTLED_THRESHOLD {
            all_settled = false;
        }
    }
    all_settled
}

/// Updates UI node position via `DerefMut` strictly when the change exceeds [`UI_UPDATE_THRESHOLD`].
fn update_node_style(node: &mut Mut<'_, Node>, phys: &NodePhysics) {
    let current_x = if let Val::Px(x) = node.left { x } else { 0.0 };
    let current_y = if let Val::Px(y) = node.top { y } else { 0.0 };

    if (phys.current_position.x - current_x).abs() > UI_UPDATE_THRESHOLD
        || (phys.current_position.y - current_y).abs() > UI_UPDATE_THRESHOLD
    {
        node.left = Val::Px(phys.current_position.x);
        node.top = Val::Px(phys.current_position.y);
    }
}

/// Syncs physics positions to persistent state when all nodes have settled.
fn sync_settled_positions(query: &PhysicsQuery, state: &mut TonaRackState) {
    let needs_sync = query.iter().any(|(_, phys, _, _, node_id_opt, _)| {
        node_id_opt.is_some_and(|node_id| {
            state.nodes.get(&node_id.0).is_some_and(|nd| {
                nd.position.distance_squared(phys.current_position) > STATE_SYNC_DIST_SQ
            })
        })
    });
    if !needs_sync {
        return;
    }
    for (_, phys, _, _, node_id_opt, _) in query.iter() {
        if let Some(node_id) = node_id_opt
            && let Some(node_data) = state.nodes.get_mut(&node_id.0)
            && node_data.position.distance_squared(phys.current_position) > STATE_SYNC_DIST_SQ
        {
            node_data.position = phys.current_position;
        }
    }
}

/// Computes the net positional correction for each node via Gauss-Seidel minimum-translation
/// relaxation so overlapping panels separate cleanly without oscillation.
fn calculate_separations(
    nodes_data: &[PhysicsNodeData],
    out_seps: &mut Vec<Vec2>,
    centers: &mut Vec<Vec2>,
) {
    let count = nodes_data.len();
    out_seps.clear();
    out_seps.resize(count, Vec2::ZERO);
    if count < 2 {
        return;
    }

    centers.clear();
    centers.extend(nodes_data.iter().map(|d| d.target + d.size * 0.5));

    for _ in 0..SEPARATION_MAX_ITERATIONS {
        let mut resolved_any = false;
        for i in 0..count {
            for j in (i + 1)..count {
                let n1 = &nodes_data[i];
                let n2 = &nodes_data[j];

                let mut diff = centers[i] - centers[j];
                if diff.length_squared() < COINCIDENT_CENTER_SQ_EPS {
                    diff = Vec2::new(
                        TIE_BREAK_BASE_PX + i as f32 * TIE_BREAK_INDEX_STEP_PX,
                        TIE_BREAK_BASE_PX,
                    );
                }

                let mtv =
                    if n1.size.x > 0.0 && n1.size.y > 0.0 && n2.size.x > 0.0 && n2.size.y > 0.0 {
                        let extent =
                            n1.size * 0.5 + n2.size * 0.5 + Vec2::splat(NODE_SEPARATION_PADDING);
                        let overlap_x = extent.x - diff.x.abs();
                        let overlap_y = extent.y - diff.y.abs();
                        if overlap_x <= 0.0 || overlap_y <= 0.0 {
                            continue;
                        }
                        if overlap_x < overlap_y {
                            Vec2::new(diff.x.signum() * overlap_x, 0.0)
                        } else {
                            Vec2::new(0.0, diff.y.signum() * overlap_y)
                        }
                    } else {
                        let min_dist = n1.radius + n2.radius + NODE_SEPARATION_PADDING;
                        let dist_sq = diff.length_squared();
                        if dist_sq >= min_dist * min_dist {
                            continue;
                        }
                        let dist = dist_sq.sqrt();
                        (diff / dist) * (min_dist - dist)
                    };

                let (w_i, w_j) = match (n1.is_pinned, n2.is_pinned) {
                    (true, false) => (0.0, 1.0),
                    (false, true) => (1.0, 0.0),
                    _ => (0.5, 0.5),
                };
                let sep_i = mtv * w_i;
                let sep_j = mtv * w_j;
                centers[i] += sep_i;
                centers[j] -= sep_j;
                out_seps[i] += sep_i;
                out_seps[j] -= sep_j;
                resolved_any = true;
            }
        }
        if !resolved_any {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::app::App;

    use super::*;
    use crate::core::state::TonaRackState;

    fn setup_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<Time>();
        app.add_plugins(PhysicsPlugin);
        app.init_resource::<TonaRackState>();
        app
    }

    #[test]
    fn test_spring_force() {
        let mut app = setup_app();

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();

        let entity = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(100.0, 0.0),
                    current_position: Vec2::ZERO,
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 100.0,
                    damping: 0.0,
                    radius: 10.0,
                },
                Node::default(),
            ))
            .id();

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();

        let phys = app.world().get::<NodePhysics>(entity).unwrap();
        let dt = app.world().resource::<Time>().delta_secs();

        assert!(dt > 0.0, "DT must be positive");
        assert!(phys.velocity.x > 0.0, "Velocity should be positive");

        let expected = 10000.0 * dt;
        assert!(
            (phys.velocity.x - expected).abs() < 50.0,
            "Velocity should match spring force, got {} expected {}",
            phys.velocity.x,
            expected
        );
    }

    #[test]
    fn test_separation_pushes_targets_apart() {
        let mut app = setup_app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
        app.update();

        let node_size = Vec2::new(50.0, 50.0);

        let e1 = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(-10.0, 0.0),
                    current_position: Vec2::new(-10.0, 0.0),
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 0.0,
                    damping: 0.0,
                    radius: 20.0,
                },
                Node::default(),
                ComputedNode {
                    size: node_size,
                    ..Default::default()
                },
            ))
            .id();

        let e2 = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(10.0, 0.0),
                    current_position: Vec2::new(10.0, 0.0),
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 0.0,
                    damping: 0.0,
                    radius: 20.0,
                },
                Node::default(),
                ComputedNode {
                    size: node_size,
                    ..Default::default()
                },
            ))
            .id();

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();

        let phys1 = app.world().get::<NodePhysics>(e1).unwrap();
        let phys2 = app.world().get::<NodePhysics>(e2).unwrap();

        assert!(
            phys1.target_position.x < -10.0,
            "Node 1 anchor should move left, got {}",
            phys1.target_position.x
        );
        assert!(
            phys2.target_position.x > 10.0,
            "Node 2 anchor should move right, got {}",
            phys2.target_position.x
        );
    }

    #[test]
    fn test_separation_fallback_radius() {
        let mut app = setup_app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
        app.update();

        let e1 = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(-10.0, 0.0),
                    current_position: Vec2::new(-10.0, 0.0),
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 0.0,
                    damping: 0.0,
                    radius: 30.0,
                },
                Node::default(),
                ComputedNode {
                    size: Vec2::ZERO,
                    ..Default::default()
                },
            ))
            .id();

        _ = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(10.0, 0.0),
                    current_position: Vec2::new(10.0, 0.0),
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 0.0,
                    damping: 0.0,
                    radius: 30.0,
                },
                Node::default(),
                ComputedNode {
                    size: Vec2::ZERO,
                    ..Default::default()
                },
            ))
            .id();

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();

        let phys1 = app.world().get::<NodePhysics>(e1).unwrap();

        assert!(
            phys1.target_position.x < -10.0,
            "Should separate left, got {:?}",
            phys1.target_position
        );
    }

    #[test]
    fn test_expanded_node_uses_full_footprint_for_separation() {
        use crate::ui::widgets::expansion::NodeExpansion;

        let mut app = setup_app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
        app.update();

        let e1 = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::ZERO,
                    current_position: Vec2::ZERO,
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 0.0,
                    damping: 0.0,
                    radius: 40.0,
                },
                Node::default(),
                ComputedNode {
                    size: Vec2::new(850.0, 320.0),
                    inverse_scale_factor: 1.0,
                    ..Default::default()
                },
                NodeExpansion {
                    target_expanded: false,
                    ..Default::default()
                },
            ))
            .id();

        let e2 = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(260.0, 0.0),
                    current_position: Vec2::new(260.0, 0.0),
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 0.0,
                    damping: 0.0,
                    radius: 40.0,
                },
                Node::default(),
                ComputedNode {
                    size: Vec2::new(180.0, 120.0),
                    inverse_scale_factor: 1.0,
                    ..Default::default()
                },
                NodeExpansion {
                    target_expanded: false,
                    ..Default::default()
                },
            ))
            .id();

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();

        let phys2_collapsed = app.world().get::<NodePhysics>(e2).unwrap();
        assert!(
            (phys2_collapsed.target_position - Vec2::new(260.0, 0.0)).length() < 1e-3,
            "Collapsed node should be bounded by COLLAPSED_NODE_MAX_EXTENT and not push neighbor, got {:?}",
            phys2_collapsed.target_position
        );

        app.world_mut()
            .get_mut::<NodeExpansion>(e1)
            .unwrap()
            .target_expanded = true;

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();

        let phys2_expanded = app.world().get::<NodePhysics>(e2).unwrap();
        assert!(
            (phys2_expanded.target_position - Vec2::new(260.0, 0.0)).length() > 10.0,
            "Expanded node must use full footprint and push overlapping neighbor away, got {:?}",
            phys2_expanded.target_position
        );
    }

    #[test]
    fn test_node_repulsion_converges_monotonically_without_oscillation() {
        let mut app = setup_app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
        app.update();

        let node_size = Vec2::new(200.0, 140.0);
        let e1 = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(100.0, 100.0),
                    current_position: Vec2::new(100.0, 100.0),
                    ..Default::default()
                },
                Node::default(),
                ComputedNode {
                    size: node_size,
                    inverse_scale_factor: 1.0,
                    ..Default::default()
                },
            ))
            .id();
        let e2 = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(180.0, 100.0),
                    current_position: Vec2::new(180.0, 100.0),
                    ..Default::default()
                },
                Node::default(),
                ComputedNode {
                    size: node_size,
                    inverse_scale_factor: 1.0,
                    ..Default::default()
                },
            ))
            .id();

        let mut prev_dist = 80.0_f32;
        for frame in 0..120 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            app.update();

            let p1 = app.world().get::<NodePhysics>(e1).unwrap().current_position;
            let p2 = app.world().get::<NodePhysics>(e2).unwrap().current_position;
            let dist = (p2.x - p1.x).abs();
            assert!(
                dist >= prev_dist - 1e-3,
                "Frame {frame}: separation must be strictly monotonic (no oscillation/swings), prev={prev_dist}, cur={dist}"
            );
            prev_dist = dist;
        }

        let phys1 = app.world().get::<NodePhysics>(e1).unwrap();
        let phys2 = app.world().get::<NodePhysics>(e2).unwrap();
        let final_gap = (phys2.current_position.x - phys1.current_position.x) - node_size.x;
        assert!(
            final_gap >= NODE_SEPARATION_PADDING - 0.5,
            "Final gap must be at least NODE_SEPARATION_PADDING ({NODE_SEPARATION_PADDING}), got {final_gap}"
        );
        assert!(
            phys1.velocity.length() < 0.01 && phys2.velocity.length() < 0.01,
            "Nodes must settle to zero velocity without endless swings: v1={:?}, v2={:?}",
            phys1.velocity,
            phys2.velocity
        );
    }

    #[test]
    fn test_zero_mass_node_does_not_produce_nan() {
        let mut app = setup_app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
        app.update();

        let entity = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(120.0, -40.0),
                    current_position: Vec2::ZERO,
                    velocity: Vec2::ZERO,
                    mass: 0.0,
                    stiffness: 24.0,
                    damping: 10.0,
                    radius: 40.0,
                },
                Node::default(),
            ))
            .id();

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();

        let phys = app.world().get::<NodePhysics>(entity).unwrap();
        assert!(
            phys.velocity.is_finite() && phys.current_position.is_finite(),
            "Zero-mass node must stay finite without NaN/Inf: vel={:?}, pos={:?}",
            phys.velocity,
            phys.current_position
        );
    }

    #[test]
    fn test_wide_collapsed_module_preserves_footprint_for_separation() {
        use crate::ui::widgets::expansion::NodeExpansion;

        let mut app = setup_app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
        app.update();

        // Universal Sequencer width (~495px) is a legitimate wide collapsed module (< 540x360).
        let wide_module = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(0.0, 0.0),
                    current_position: Vec2::new(0.0, 0.0),
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 0.0,
                    damping: 0.0,
                    radius: 40.0,
                },
                Node::default(),
                ComputedNode {
                    size: Vec2::new(495.0, 160.0),
                    inverse_scale_factor: 1.0,
                    ..Default::default()
                },
                NodeExpansion {
                    target_expanded: false,
                    ..Default::default()
                },
            ))
            .id();

        // Neighbor placed at x = 450.0 overlaps a 495px module along X (overlap_x = 65 < overlap_y = 140),
        // though it would have missed a shrunk 220px cap by 230px.
        let neighbor = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(450.0, 0.0),
                    current_position: Vec2::new(450.0, 0.0),
                    velocity: Vec2::ZERO,
                    mass: 1.0,
                    stiffness: 0.0,
                    damping: 0.0,
                    radius: 40.0,
                },
                Node::default(),
                ComputedNode {
                    size: Vec2::new(180.0, 120.0),
                    inverse_scale_factor: 1.0,
                    ..Default::default()
                },
                NodeExpansion {
                    target_expanded: false,
                    ..Default::default()
                },
            ))
            .id();

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();

        let wide_phys = app.world().get::<NodePhysics>(wide_module).unwrap();
        let neighbor_phys = app.world().get::<NodePhysics>(neighbor).unwrap();
        assert!(
            wide_phys.target_position.x < -10.0 && neighbor_phys.target_position.x > 450.0 + 10.0,
            "Wide collapsed module (495x160) must preserve its footprint and separate overlapping neighbor, got wide={:?}, neighbor={:?}",
            wide_phys.target_position,
            neighbor_phys.target_position
        );
    }

    #[test]
    fn test_computed_node_size_growth_wakes_settled_physics_without_oscillation() {
        let mut app = setup_app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
        app.update();

        let top_mixer = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(100.0, 100.0),
                    current_position: Vec2::new(100.0, 100.0),
                    ..Default::default()
                },
                Node::default(),
                ComputedNode {
                    size: Vec2::new(300.0, 190.0),
                    inverse_scale_factor: 1.0,
                    ..Default::default()
                },
            ))
            .id();

        let below_neighbor = app
            .world_mut()
            .spawn((
                NodePhysics {
                    target_position: Vec2::new(100.0, 330.0),
                    current_position: Vec2::new(100.0, 330.0),
                    ..Default::default()
                },
                Node::default(),
                ComputedNode {
                    size: Vec2::new(300.0, 180.0),
                    inverse_scale_factor: 1.0,
                    ..Default::default()
                },
            ))
            .id();

        // Settle initial non-overlapping layout (gap = 40px > 30px).
        for _ in 0..4 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            app.update();
        }
        assert_eq!(
            app.world()
                .get::<NodePhysics>(below_neighbor)
                .unwrap()
                .target_position,
            Vec2::new(100.0, 330.0)
        );

        // Simulate plugging new cables into Mixer growing its ComputedNode height from 190 -> 280.
        app.world_mut()
            .get_mut::<ComputedNode>(top_mixer)
            .unwrap()
            .size = Vec2::new(300.0, 280.0);

        for _ in 0..60 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            app.update();
        }

        let p_top = app.world().get::<NodePhysics>(top_mixer).unwrap();
        let p_bot = app.world().get::<NodePhysics>(below_neighbor).unwrap();
        let target_gap_y = (p_bot.target_position.y - p_top.target_position.y) - 280.0;
        let gap_y = (p_bot.current_position.y - p_top.current_position.y) - 280.0;
        assert!(
            target_gap_y >= NODE_SEPARATION_PADDING - 0.05,
            "Growing ComputedNode must separate target anchors to >= {NODE_SEPARATION_PADDING}px, got {target_gap_y}"
        );
        assert!(
            gap_y >= NODE_SEPARATION_PADDING - 2.1,
            "Growing ComputedNode must immediately wake physics and separate visual positions within snap epsilon, got {gap_y}"
        );
    }
}
