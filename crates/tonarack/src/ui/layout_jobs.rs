use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    ui::{Node, PositionType, Val},
};

use crate::ui::widgets::{
    node::{NodeBody, NodeInputContainer, NodeOutputContainer, NodePortLocations},
    ports::Port,
};

/// Query for the main Node entities.
type NodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static mut NodePortLocations>,
        &'static Children,
        Option<&'static ComputedNode>,
        Has<crate::ui::widgets::node::NodeCollapsed>,
    ),
    (With<crate::audio::graph::NodeId>, Without<NodeBody>),
>;

/// Query for Input/Output Containers.
type ContainerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static Children>,
        Option<&'static NodeInputContainer>,
        Option<&'static NodeOutputContainer>,
    ),
    (Without<Port>, Without<NodeBody>, Without<NodePortLocations>),
>;

/// Query for Port Wrappers.
type WrapperQuery<'w, 's> =
    Query<'w, 's, (Entity, Option<&'static Port>, Option<&'static mut Node>), Without<NodeBody>>;

/// Minimum non-zero total UI scale used to prevent division-by-zero when a window is minimized.
const MIN_TOTAL_SCALE: f32 = 1e-4;
/// Logical node header height matching `ui::widgets::node::HEADER_HEIGHT`.
const HEADER_HEIGHT: f32 = 26.0;

type LayoutDirtyFilter = Or<(
    Added<crate::audio::graph::NodeId>,
    Without<NodePortLocations>,
    Added<Port>,
    Changed<Port>,
    Changed<ComputedNode>,
    Changed<bevy::ui::UiGlobalTransform>,
    Added<crate::ui::widgets::node::NodeCollapsed>,
)>;

type LayoutDirtyQuery<'w, 's> = Query<
    'w,
    's,
    (),
    (
        Or<(
            With<crate::audio::graph::NodeId>,
            With<Port>,
            With<crate::ui::widgets::ports::PortCircle>,
        )>,
        LayoutDirtyFilter,
    ),
>;

#[derive(SystemParam)]
pub struct PortLayoutParams<'w, 's> {
    pub commands: Commands<'w, 's>,
    pub node_query: NodeQuery<'w, 's>,
    pub body_query: Query<'w, 's, (&'static Children, &'static Node), With<NodeBody>>,
    pub container_query: ContainerQuery<'w, 's>,
    pub wrapper_query: WrapperQuery<'w, 's>,
    pub window_query: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    pub node_transform_query:
        Query<'w, 's, (&'static bevy::ui::UiGlobalTransform, &'static ComputedNode)>,
    pub port_transform_query: Query<'w, 's, &'static bevy::ui::UiGlobalTransform>,
    pub children_query: Query<'w, 's, &'static Children>,
    pub port_circle_query: Query<'w, 's, (), With<crate::ui::widgets::ports::PortCircle>>,
    pub dirty_query: LayoutDirtyQuery<'w, 's>,
    pub removed_ports: RemovedComponents<'w, 's, Port>,
    pub removed_collapsed: RemovedComponents<'w, 's, crate::ui::widgets::node::NodeCollapsed>,
    pub ui_scale: Option<Res<'w, UiScale>>,
    pub scaler_query: Query<'w, 's, &'static UiTransform, With<crate::ui::editor::GraphScaler>>,
    pub scratch_stack: Local<'s, Vec<Entity>>,
    pub last_total_scale: Local<'s, f32>,
}

impl std::fmt::Debug for PortLayoutParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PortLayoutParams")
            .field("node_query", &"NodeQuery")
            .field("body_query", &"BodyQuery")
            .finish_non_exhaustive()
    }
}

struct LayoutQueries<'a, 'w, 's> {
    body_query: &'a Query<'w, 's, (&'static Children, &'static Node), With<NodeBody>>,
    container_query: &'a ContainerQuery<'w, 's>,
    wrapper_query: &'a mut WrapperQuery<'w, 's>,
    port_transform_query: &'a Query<'w, 's, &'static bevy::ui::UiGlobalTransform>,
    children_query: &'a Query<'w, 's, &'static Children>,
    port_circle_query: &'a Query<'w, 's, (), With<crate::ui::widgets::ports::PortCircle>>,
    scratch_stack: &'a mut Vec<Entity>,
}

struct NodeContext<'a, 'w> {
    locations: &'a mut Mut<'w, NodePortLocations>,
    children: &'a Children,
    computed_node_opt: Option<&'a ComputedNode>,
    node_measurements: Option<(&'a bevy::ui::UiGlobalTransform, &'a ComputedNode)>,
    total_scale: f32,
    is_collapsed: bool,
}

/// Updates the `NodePortLocations` resource on each Node.
///
/// Calculates the logical offsets of its ports based on simple vertical stacking rules.
/// Use this as the "Source of Truth" for where ports *should* be.
pub fn update_node_port_locations(mut params: PortLayoutParams) {
    const SCALE_EPS: f32 = 1e-4;

    let had_removal =
        params.removed_ports.read().count() > 0 || params.removed_collapsed.read().count() > 0;
    let scale_factor = params.ui_scale.as_ref().map_or(1.0, |s| s.0);
    let scaler_scale = params
        .scaler_query
        .iter()
        .next()
        .map_or(1.0, |t| t.scale.x.abs().max(MIN_TOTAL_SCALE));
    let dpi = params
        .window_query
        .iter()
        .next()
        .map_or(1.0, bevy::prelude::Window::scale_factor);
    let total_scale = (scale_factor * scaler_scale * dpi).max(MIN_TOTAL_SCALE);
    let scale_changed = (total_scale - *params.last_total_scale).abs() > SCALE_EPS;

    if !scale_changed && !had_removal && params.dirty_query.is_empty() {
        return;
    }
    *params.last_total_scale = total_scale;

    let PortLayoutParams {
        mut commands,
        mut node_query,
        body_query,
        container_query,
        mut wrapper_query,
        node_transform_query,
        port_transform_query,
        children_query,
        port_circle_query,
        mut scratch_stack,
        ..
    } = params;

    for (entity, mut locations_opt, children, computed_node_opt, is_collapsed) in &mut node_query {
        // Ensure NodePortLocations exists
        let Some(ref mut locations) = locations_opt else {
            commands.entity(entity).insert(NodePortLocations::default());
            continue;
        };

        // Setup context for processing this node. Ignore default 0x0 `ComputedNode`
        // auto-inserted by `Node` before UI layout has run so newly spawned nodes
        // use `fallback_offset` instead of collapsing every port to `(0, 0)`.
        let has_valid_layout =
            computed_node_opt.is_some_and(|c| c.size().x > 0.0 && c.size().y > 0.0);
        let computed_node_opt = if has_valid_layout {
            computed_node_opt
        } else {
            None
        };
        let node_measurements = if has_valid_layout {
            match node_transform_query.get(entity) {
                Ok(m) => Some(m),
                Err(e) => {
                    trace!("node_transform_query.get({entity:?}) miss: {e}");
                    None
                }
            }
        } else {
            None
        };

        let mut queries = LayoutQueries {
            body_query: &body_query,
            container_query: &container_query,
            wrapper_query: &mut wrapper_query,
            port_transform_query: &port_transform_query,
            children_query: &children_query,
            port_circle_query: &port_circle_query,
            scratch_stack: &mut scratch_stack,
        };

        let mut ctx = NodeContext {
            locations,
            children,
            computed_node_opt,
            node_measurements,
            total_scale,
            is_collapsed,
        };

        process_single_node(&mut ctx, &mut queries);
    }
}

fn process_single_node(ctx: &mut NodeContext<'_, '_>, queries: &mut LayoutQueries) {
    // Find NodeBody child
    let Some(body_entity) = ctx
        .children
        .iter()
        .find(|c| queries.body_query.contains(*c))
    else {
        return;
    };
    let Ok((body_children, _)) = queries.body_query.get(body_entity) else {
        return;
    };

    // Find Containers
    let mut input_container = None;
    let mut output_container = None;

    for &child in body_children {
        if let Ok((e, children_opt, is_in, is_out)) = queries.container_query.get(child) {
            if is_in.is_some() {
                input_container = Some((e, children_opt));
            }
            if is_out.is_some() {
                output_container = Some((e, children_opt));
            }
        }
    }

    if let Some((_, Some(port_wrappers))) = input_container {
        process_input_ports(port_wrappers, ctx, queries, HEADER_HEIGHT);
    } else if !ctx.locations.inputs.is_empty() {
        ctx.locations.inputs.clear();
    }

    if let Some((_, Some(port_wrappers))) = output_container {
        process_output_ports(port_wrappers, ctx, queries, HEADER_HEIGHT);
    } else if !ctx.locations.outputs.is_empty() {
        ctx.locations.outputs.clear();
    }
}

fn process_input_ports(
    port_wrappers: &Children,
    ctx: &mut NodeContext<'_, '_>,
    queries: &mut LayoutQueries,
    header_height: f32,
) {
    let mut local_y = 8.0;
    let container_x_offset = 1.0 + 4.0 + 4.0;
    let mut active_count = 0usize;

    for &wrapper_entity in port_wrappers {
        if let Ok((_, port_opt, wrapper_node_opt)) = queries.wrapper_query.get_mut(wrapper_entity)
            && let (Some(port), Some(mut wrapper_node)) = (port_opt, wrapper_node_opt)
        {
            active_count += 1;
            let fallback_offset = if ctx.is_collapsed {
                Vec2::new(6.0, 14.0)
            } else {
                Vec2::new(container_x_offset + 16.0, header_height + local_y + 12.0)
            };

            let offset = if ctx.is_collapsed {
                fallback_offset
            } else {
                calculate_port_offset(
                    wrapper_entity,
                    fallback_offset,
                    ctx,
                    queries.port_circle_query,
                    queries.children_query,
                    queries.port_transform_query,
                    queries.scratch_stack,
                )
            };

            if let Some(&existing) = ctx.locations.inputs.get(port.pin_id.as_str()) {
                if (existing - offset).length_squared() > 1e-6
                    && let Some(slot) = ctx.locations.inputs.get_mut(port.pin_id.as_str())
                {
                    *slot = offset;
                }
            } else {
                ctx.locations.inputs.insert(port.pin_id.clone(), offset);
            }

            // Visual Style Resets (only mutate if changed to avoid dirtying Bevy UI layout every frame)
            if wrapper_node.position_type != PositionType::Relative
                || wrapper_node.left != Val::Auto
                || wrapper_node.right != Val::Auto
                || wrapper_node.top != Val::Auto
            {
                wrapper_node.position_type = PositionType::Relative;
                wrapper_node.left = Val::Auto;
                wrapper_node.right = Val::Auto;
                wrapper_node.top = Val::Auto;
            }

            if wrapper_node.display != bevy::ui::Display::None {
                local_y += 28.0;
            }
        }
    }

    if ctx.locations.inputs.len() > active_count {
        ctx.locations.inputs.retain(|pin_id, _| {
            port_wrappers.iter().any(|w| {
                queries
                    .wrapper_query
                    .get(w)
                    .is_ok_and(|(_, p, _)| p.is_some_and(|port| &port.pin_id == pin_id))
            })
        });
    }
}

fn process_output_ports(
    port_wrappers: &Children,
    ctx: &mut NodeContext<'_, '_>,
    queries: &mut LayoutQueries,
    header_height: f32,
) {
    let mut local_y = 8.0;
    let mut active_count = 0usize;

    let computed_width = ctx
        .computed_node_opt
        .map_or(150.0 * ctx.total_scale, |c| c.size().x);
    let node_width = computed_width / ctx.total_scale;
    // padding(16) + border(1) + margin(4) + offset
    let cable_x = node_width - 16.0 - 1.0 - 4.0 + 4.0;

    for &wrapper_entity in port_wrappers {
        if let Ok((_, port_opt, wrapper_node_opt)) = queries.wrapper_query.get_mut(wrapper_entity)
            && let (Some(port), Some(mut wrapper_node)) = (port_opt, wrapper_node_opt)
        {
            active_count += 1;
            let fallback_offset = if ctx.is_collapsed {
                Vec2::new((node_width - 6.0).max(6.0), 14.0)
            } else {
                Vec2::new(cable_x, header_height + local_y + 12.0)
            };

            let offset = if ctx.is_collapsed {
                fallback_offset
            } else {
                calculate_port_offset(
                    wrapper_entity,
                    fallback_offset,
                    ctx,
                    queries.port_circle_query,
                    queries.children_query,
                    queries.port_transform_query,
                    queries.scratch_stack,
                )
            };

            if let Some(&existing) = ctx.locations.outputs.get(port.pin_id.as_str()) {
                if (existing - offset).length_squared() > 1e-6
                    && let Some(slot) = ctx.locations.outputs.get_mut(port.pin_id.as_str())
                {
                    *slot = offset;
                }
            } else {
                ctx.locations.outputs.insert(port.pin_id.clone(), offset);
            }

            if wrapper_node.position_type != PositionType::Relative
                || wrapper_node.left != Val::Auto
                || wrapper_node.right != Val::Auto
                || wrapper_node.top != Val::Auto
            {
                wrapper_node.position_type = PositionType::Relative;
                wrapper_node.left = Val::Auto;
                wrapper_node.right = Val::Auto;
                wrapper_node.top = Val::Auto;
            }

            if wrapper_node.display != bevy::ui::Display::None {
                local_y += 28.0;
            }
        }
    }

    if ctx.locations.outputs.len() > active_count {
        ctx.locations.outputs.retain(|pin_id, _| {
            port_wrappers.iter().any(|w| {
                queries
                    .wrapper_query
                    .get(w)
                    .is_ok_and(|(_, p, _)| p.is_some_and(|port| &port.pin_id == pin_id))
            })
        });
    }
}

fn calculate_port_offset(
    port_entity: Entity,
    fallback: Vec2,
    ctx: &NodeContext<'_, '_>,
    port_circle_query: &Query<'_, '_, (), With<crate::ui::widgets::ports::PortCircle>>,
    children_query: &Query<'_, '_, &Children>,
    port_transform_query: &Query<'_, '_, &bevy::ui::UiGlobalTransform>,
    stack: &mut Vec<Entity>,
) -> Vec2 {
    let mut exact_port_entity = port_entity;

    // Find the actual PortCircle child entity via traversal reusing scratch buffer
    stack.clear();
    stack.push(port_entity);
    while let Some(current) = stack.pop() {
        if port_circle_query.contains(current) {
            exact_port_entity = current;
            break;
        }
        if let Ok(children) = children_query.get(current) {
            stack.extend_from_slice(children);
        }
    }

    if let Some((node_gt, node_computed)) = ctx.node_measurements
        && let Ok(port_gt) = port_transform_query.get(exact_port_entity)
    {
        let node_pos = node_gt.as_daffine2().translation.as_vec2();
        let port_pos = port_gt.as_daffine2().translation.as_vec2();
        let node_size = node_computed.size();

        // Convert to Top-Left Relative (Y-Down)
        let node_top_left = Vec2::new(
            node_pos.x - node_size.x / 2.0,
            node_pos.y - node_size.y / 2.0,
        );

        let visual_offset = Vec2::new(port_pos.x - node_top_left.x, port_pos.y - node_top_left.y);

        return visual_offset / ctx.total_scale;
    }
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::graph::{DataType, NodeId};

    #[test]
    fn test_zero_ui_scale_produces_finite_offsets_and_uses_aligned_header_height() {
        let mut app = App::new();
        app.insert_resource(UiScale(0.0));
        app.add_systems(Update, update_node_port_locations);

        let node_id = NodeId::new();
        let in_port = app
            .world_mut()
            .spawn((
                Node::default(),
                Port {
                    node_id,
                    pin_id: "in".to_string(),
                    data_type: DataType::Audio,
                    is_input: true,
                },
            ))
            .id();
        let out_port = app
            .world_mut()
            .spawn((
                Node::default(),
                Port {
                    node_id,
                    pin_id: "out".to_string(),
                    data_type: DataType::Audio,
                    is_input: false,
                },
            ))
            .id();
        let in_container = app
            .world_mut()
            .spawn((Node::default(), NodeInputContainer))
            .add_child(in_port)
            .id();
        let out_container = app
            .world_mut()
            .spawn((Node::default(), NodeOutputContainer))
            .add_child(out_port)
            .id();
        let body = app
            .world_mut()
            .spawn((Node::default(), NodeBody))
            .add_children(&[in_container, out_container])
            .id();
        // Omit ComputedNode so fallback layout math is exercised directly, and notice
        // TonaRackState is intentionally NOT registered to verify the unused param was removed.
        let root = app
            .world_mut()
            .spawn((Node::default(), node_id, NodePortLocations::default()))
            .add_child(body)
            .id();

        app.update();

        let locs = app.world().get::<NodePortLocations>(root).unwrap();
        let in_offset = locs.inputs.get("in").expect("input port offset");
        let out_offset = locs.outputs.get("out").expect("output port offset");
        assert!(
            in_offset.is_finite(),
            "input offset must be finite, got {in_offset:?}"
        );
        assert!(
            out_offset.is_finite(),
            "output offset must be finite, got {out_offset:?}"
        );
        assert!(
            (in_offset.y - (HEADER_HEIGHT + 20.0)).abs() < 1e-4,
            "fallback input Y must align with HEADER_HEIGHT ({HEADER_HEIGHT}), got {}",
            in_offset.y
        );
    }
}
