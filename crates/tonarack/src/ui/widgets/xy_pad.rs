use bevy::prelude::*;
use vut::widget::Widget;

/// An XY Pad widget for controlling two float parameters (0..1).
#[derive(Component, Debug)]
pub struct XyPad {
    /// The display label.
    pub label: String,
    /// The parameter name for X.
    pub param_x: String,
    /// The parameter name for Y.
    pub param_y: String,
    /// Optional parameter name for Gate (1.0 when touching, 0.0 when released).
    pub param_gate: Option<String>,
    /// The current value (0..1 for both).
    pub value: Vec2,
    /// The entity for the label text (to update while dragging).
    pub label_entity: Option<Entity>,
}

/// Spawns an XY Pad widget.
pub fn spawn_xy_pad(
    commands: &mut Commands,
    parent: Entity,
    label: &str,
    param_x: &str,
    param_y: &str,
    param_gate: Option<&str>,
    initial: Vec2,
) {
    let mut widget_entity = Entity::PLACEHOLDER;
    commands.entity(parent).with_children(|p| {
        let env = vut::environment::VutEnvironment::default();
        let mut xy_pad = vut::widgets::xy_pad::XyPad::new();
        xy_pad = xy_pad.bounds(0.0, 1.0, 0.0, 1.0);
        widget_entity = xy_pad.spawn(p, &env);
    });

    commands.entity(widget_entity).insert((
        crate::ui::widgets::expansion::ParameterItem {
            param_name: param_x.to_string(),
            expanded_height: 0.0,
        },
        XyPad {
            label: label.to_string(),
            param_x: param_x.to_string(),
            param_y: param_y.to_string(),
            param_gate: param_gate.map(std::string::ToString::to_string),
            value: initial,
            label_entity: None,
        },
    ));
}

pub fn sync_xypad_state_to_tonarack_pad(
    mut query: Query<
        (&mut XyPad, &vut::widgets::xy_pad::XyPadState),
        Changed<vut::widgets::xy_pad::XyPadState>,
    >,
) {
    for (mut pad, state) in &mut query {
        if (pad.value.x - state.x).abs() > f32::EPSILON
            || (pad.value.y - state.y).abs() > f32::EPSILON
        {
            pad.value.x = state.x;
            pad.value.y = state.y;
        }
    }
}

pub fn sync_tonarack_pad_to_xypad_state(
    mut query: Query<(&XyPad, &mut vut::widgets::xy_pad::XyPadState), Changed<XyPad>>,
) {
    for (pad, mut state) in &mut query {
        if (state.x - pad.value.x).abs() > f32::EPSILON
            || (state.y - pad.value.y).abs() > f32::EPSILON
        {
            state.x = pad.value.x;
            state.y = pad.value.y;
        }
    }
}

use crate::audio::graph::NodeId;

/// Restores XY Pad values from node state.
pub fn restore_xy_pad_values(
    mut pads: Query<(&mut XyPad, &mut vut::widgets::xy_pad::XyPadState, &ChildOf), Added<XyPad>>,
    parents: Query<&ChildOf>,
    node_id_query: Query<&NodeId>,
    tonarack_state: Res<crate::core::state::TonaRackState>,
) {
    for (mut pad, mut state, parent) in &mut pads {
        let mut current = parent.0;
        let mut target_node_id = None;
        for _ in 0..10 {
            if let Ok(node_id) = node_id_query.get(current) {
                target_node_id = Some(node_id.0);
                break;
            }
            if let Ok(next_parent) = parents.get(current) {
                current = next_parent.0;
            } else {
                break;
            }
        }

        if let Some(uuid) = target_node_id
            && let Some(node_data) = tonarack_state.nodes.get(&uuid)
        {
            if let Some(audio_engine::graph::DataValue::Control(val)) =
                node_data.state.get_parameter(&pad.param_x)
            {
                pad.value.x = val;
                state.x = val;
            }
            if let Some(audio_engine::graph::DataValue::Control(val)) =
                node_data.state.get_parameter(&pad.param_y)
            {
                pad.value.y = val;
                state.y = val;
            }
        }
    }
}

/// Minimum normalized X/Y delta required before emitting a parameter change during drag.
const XY_PAD_VALUE_CHANGE_EPSILON: f32 = 0.001;
/// Sentinel previous value used before an XY pad's first tracked frame.
const XY_PAD_UNINITIALIZED_SENTINEL: Vec2 = Vec2::new(-1.0, -1.0);

/// Per-system tracking state for [`handle_xy_pad_parameter_updates`], pruned on despawn.
#[derive(Default, Debug)]
pub struct XyPadTrackingState {
    last_drag_state: std::collections::HashMap<Entity, bool>,
    last_values: std::collections::HashMap<Entity, Vec2>,
}

/// Helper system to sync XY pad parameter updates to the backend.
pub fn handle_xy_pad_parameter_updates(
    pads: Query<(Entity, &XyPad, &vut::widgets::xy_pad::XyPadState, &ChildOf)>,
    mut tracking: Local<XyPadTrackingState>,
    parent_query: Query<&ChildOf>,
    mut app_events: MessageWriter<crate::core::events::AppEvent>,
    node_id_query: Query<&crate::audio::graph::NodeId>,
) {
    tracking.last_drag_state.retain(|&e, _| pads.contains(e));
    tracking.last_values.retain(|&e, _| pads.contains(e));

    for (entity, pad, state, parent) in &pads {
        let is_dragging = state.is_dragging;
        let was_dragging = matches!(tracking.last_drag_state.get(&entity), Some(&true));
        let last_val = tracking
            .last_values
            .get(&entity)
            .copied()
            .unwrap_or(XY_PAD_UNINITIALIZED_SENTINEL);

        let mut emit_x_y = false;
        let mut gate_change = None;

        if is_dragging && !was_dragging {
            gate_change = Some(1.0);
        } else if !is_dragging && was_dragging {
            gate_change = Some(0.0);
            emit_x_y = true;
        } else if is_dragging
            && ((pad.value.x - last_val.x).abs() > XY_PAD_VALUE_CHANGE_EPSILON
                || (pad.value.y - last_val.y).abs() > XY_PAD_VALUE_CHANGE_EPSILON)
        {
            emit_x_y = true;
        }

        tracking.last_drag_state.insert(entity, is_dragging);
        tracking.last_values.insert(entity, pad.value);

        if emit_x_y || gate_change.is_some() {
            let mut current = parent.0;
            for _ in 0..6 {
                if let Ok(node_id) = node_id_query.get(current) {
                    if emit_x_y {
                        app_events.write(crate::core::events::AppEvent::ParameterChange {
                            node_id: node_id.0,
                            param_name: pad.param_x.clone(),
                            value: pad.value.x,
                        });
                        app_events.write(crate::core::events::AppEvent::ParameterChange {
                            node_id: node_id.0,
                            param_name: pad.param_y.clone(),
                            value: pad.value.y,
                        });
                    }
                    if let Some(val) = gate_change
                        && let Some(gate_param) = &pad.param_gate
                    {
                        app_events.write(crate::core::events::AppEvent::ParameterChange {
                            node_id: node_id.0,
                            param_name: gate_param.clone(),
                            value: val,
                        });
                    }
                    break;
                }
                if let Ok(parent) = parent_query.get(current) {
                    current = parent.0;
                } else {
                    break;
                }
            }
        }
    }
}

/// Plugin for the XY Pad widget.
#[derive(Debug)]
pub struct XyPadPlugin;

impl Plugin for XyPadPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<vut::widgets::VutWidgetsPlugin>() {
            app.add_systems(
                Update,
                (
                    vut::widgets::xy_pad::handle_xypad_touch_and_keyboard,
                    vut::widgets::xy_pad::update_xypad_visuals,
                )
                    .chain(),
            );
        }
        app.add_systems(
            Update,
            (
                restore_xy_pad_values,
                sync_xypad_state_to_tonarack_pad
                    .after(vut::widgets::xy_pad::handle_xypad_touch_and_keyboard),
                sync_tonarack_pad_to_xypad_state,
                handle_xy_pad_parameter_updates.before(vut::widgets::xy_pad::update_xypad_visuals),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::SystemState;

    use super::*;

    type XyPadSysParams<'w, 's> = (
        Query<
            'w,
            's,
            (
                Entity,
                &'static XyPad,
                &'static vut::widgets::xy_pad::XyPadState,
                &'static ChildOf,
            ),
        >,
        Local<'s, XyPadTrackingState>,
        Query<'w, 's, &'static ChildOf>,
        MessageWriter<'w, crate::core::events::AppEvent>,
        Query<'w, 's, &'static NodeId>,
    );

    #[test]
    fn test_xy_pad_prunes_despawned_entities_from_tracking_state() {
        let mut app = App::new();
        app.add_message::<crate::core::events::AppEvent>();

        let node_entity = app.world_mut().spawn(NodeId::new()).id();
        let pad_entity = app
            .world_mut()
            .spawn((
                XyPad {
                    label: "XY".to_string(),
                    param_x: "x".to_string(),
                    param_y: "y".to_string(),
                    param_gate: Some("gate".to_string()),
                    value: Vec2::new(0.25, 0.75),
                    label_entity: None,
                },
                vut::widgets::xy_pad::XyPadState {
                    x: 0.25,
                    y: 0.75,
                    is_dragging: true,
                },
                ChildOf(node_entity),
            ))
            .id();

        let mut sys_state: SystemState<XyPadSysParams> = SystemState::new(app.world_mut());
        {
            let (pads, tracking, parents, events, node_ids) = sys_state
                .get_mut(app.world_mut())
                .expect("xy pad system params");
            handle_xy_pad_parameter_updates(pads, tracking, parents, events, node_ids);
        }
        {
            let (_, tracking, _, _, _) = sys_state
                .get_mut(app.world_mut())
                .expect("xy pad system params");
            assert!(tracking.last_drag_state.contains_key(&pad_entity));
            assert!(tracking.last_values.contains_key(&pad_entity));
        }

        assert!(app.world_mut().despawn(pad_entity));
        {
            let (pads, tracking, parents, events, node_ids) = sys_state
                .get_mut(app.world_mut())
                .expect("xy pad system params");
            handle_xy_pad_parameter_updates(pads, tracking, parents, events, node_ids);
        }
        {
            let (_, tracking, _, _, _) = sys_state
                .get_mut(app.world_mut())
                .expect("xy pad system params");
            assert!(
                tracking.last_drag_state.is_empty(),
                "Despawned XY pad must be pruned from last_drag_state"
            );
            assert!(
                tracking.last_values.is_empty(),
                "Despawned XY pad must be pruned from last_values"
            );
        }
    }
}
