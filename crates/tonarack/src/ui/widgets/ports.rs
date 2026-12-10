use bevy::{
    prelude::*,
    ui::{Overflow, UiRect},
};
use vut::Interaction;

use crate::{
    audio::graph::{DataType, NodeId},
    modules::core::{InputPort, OutputPort, PortDataType},
    ui::theme::Theme,
};

/// Component representing a connection port on a node.
#[derive(Component, Debug, Default)]
pub struct Port {
    /// The ID of the node this port belongs to.
    pub node_id: NodeId,
    /// The name of the pin (input/output).
    pub pin_id: String,
    /// The data type carried by this port
    pub data_type: DataType,
    /// Whether this is an input port (true) or output port (false).
    pub is_input: bool,
}

/// Marker component attached to ports declared mandatory (`PortType::Mandatory`) on their module definition.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Component)]
pub struct RequiredPort;

#[derive(Component, Debug, Default)]
/// Marker for the visual circle inside a port.
pub struct PortCircle;

/// Marker for the inner 3.5mm jack bore / seated center pin inside [`PortCircle`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct PortBore;

/// Marker for the pin identifier text label inside a [`Port`] row.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct PortLabel;

#[derive(Debug)]
pub struct SpawnPortParams<'a> {
    pub asset_server: &'a AssetServer,
    pub parent: Entity,
    pub pin_id: &'a str,
    pub data_type: DataType,
    pub is_input: bool,
    pub is_required: bool,
    pub documentation: &'a str,
    pub node_id: NodeId,
}

/// Estimated horizontal advance per character for 11.5px port label text.
pub const PORT_CHAR_WIDTH_ESTIMATE_PX: f32 = 7.5;
/// Outer margin around each port row wrapper.
pub const PORT_ROW_MARGIN_PX: f32 = 2.0;
/// Rigid vertical height of each port row wrapper.
pub const PORT_ROW_HEIGHT_PX: f32 = 25.0;
/// Horizontal gap between the port socket hitbox and its pin label text.
pub const PORT_LABEL_COLUMN_GAP_PX: f32 = 5.0;
/// Touch-friendly width and height of the port socket hitbox.
pub const PORT_HITBOX_SIZE_PX: f32 = 26.0;
/// Right margin of the port socket hitbox.
pub const PORT_HITBOX_RIGHT_MARGIN_PX: f32 = 1.0;
/// Horizontal non-label chrome of a port row (`2 * margin + hitbox + hitbox_margin + column_gap` = `36.0px`).
pub const PORT_ROW_CHROME_WIDTH_PX: f32 = 2.0 * PORT_ROW_MARGIN_PX
    + PORT_HITBOX_SIZE_PX
    + PORT_HITBOX_RIGHT_MARGIN_PX
    + PORT_LABEL_COLUMN_GAP_PX;
/// Minimum column width for a non-empty port container.
pub const PORT_MIN_COLUMN_WIDTH_PX: f32 = 44.0;
/// Minimum column width for an empty input port container.
pub const INPUT_PORT_EMPTY_MIN_WIDTH_PX: f32 = 24.0;
/// Visual diameter of the circular hardware jack socket.
const PORT_SOCKET_SIZE_PX: f32 = 14.0;
/// Visual diameter of the jet-black inner 3.5mm jack bore inside each port socket.
const PORT_SOCKET_BORE_SIZE_PX: f32 = 5.0;
/// Jet-black inner jack bore color.
const PORT_SOCKET_BORE_COLOR: Color = Color::srgb(0.05, 0.06, 0.08);
/// Border thickness of the circular hardware jack socket.
const PORT_SOCKET_BORDER_PX: f32 = 1.5;
/// Corner radius percentage making the socket circular.
const PORT_SOCKET_RADIUS_PERCENT: f32 = 50.0;
/// Z-index keeping port sockets above node chrome.
const PORT_SOCKET_Z_INDEX: i32 = 20;
/// Font size for port pin labels.
const PORT_LABEL_FONT_SIZE_PX: f32 = 11.5;
/// Dark metallic socket rim border color.
const PORT_SOCKET_RIM_COLOR: Color = Color::srgb(0.16, 0.18, 0.22);

/// Spawns input ports for a node based on its definition.
///
/// Required ports and primary audio/MIDI signal ports are spawned before optional
/// control modulation ports so connected/required ports stay at the top of the
/// column and never shift vertically when optional ports are revealed on expand.
pub fn spawn_input_ports(
    commands: &mut Commands,
    asset_server: &AssetServer,
    parent: Entity,
    definition: &audio_engine::graph::NodeDefinition,
    node_id: NodeId,
) {
    let max_chars = definition
        .inputs
        .iter()
        .fold(0usize, |acc, p| acc.max(p.name.len()));
    let col_min_width = if definition.inputs.is_empty() {
        INPUT_PORT_EMPTY_MIN_WIDTH_PX
    } else {
        (max_chars as f32 * PORT_CHAR_WIDTH_ESTIMATE_PX + PORT_ROW_CHROME_WIDTH_PX)
            .max(PORT_MIN_COLUMN_WIDTH_PX)
    };
    commands
        .entity(parent)
        .entry::<Node>()
        .and_modify(move |mut node| {
            node.min_width = Val::Px(col_min_width);
        });

    let mut ordered_inputs: Vec<&audio_engine::graph::PortDefinition> =
        definition.inputs.iter().collect();
    ordered_inputs.sort_by_key(|port_def| !port_def.required.is_mandatory());

    for port_def in ordered_inputs {
        let primary_type = port_def.data_types.first().unwrap_or(&DataType::Control);
        spawn_port(
            commands,
            SpawnPortParams {
                asset_server,
                parent,
                pin_id: &port_def.name,
                data_type: *primary_type,
                is_input: true,
                is_required: port_def.required.is_mandatory(),
                documentation: &port_def.documentation,
                node_id,
            },
        );
    }
}

/// Spawns output ports for a node based on its definition.
pub fn spawn_output_ports(
    commands: &mut Commands,
    asset_server: &AssetServer,
    parent: Entity,
    definition: &audio_engine::graph::NodeDefinition,
    node_id: NodeId,
) {
    let max_chars = definition
        .outputs
        .iter()
        .fold(0usize, |acc, p| acc.max(p.name.len()));
    let col_min_width = (max_chars as f32 * PORT_CHAR_WIDTH_ESTIMATE_PX + PORT_ROW_CHROME_WIDTH_PX)
        .max(PORT_MIN_COLUMN_WIDTH_PX);
    commands
        .entity(parent)
        .entry::<Node>()
        .and_modify(move |mut node| {
            node.min_width = Val::Px(col_min_width);
        });

    let mut ordered_outputs: Vec<&audio_engine::graph::PortDefinition> =
        definition.outputs.iter().collect();
    ordered_outputs.sort_by_key(|port_def| !port_def.required.is_mandatory());

    for port_def in ordered_outputs {
        let primary_type = port_def.data_types.first().unwrap_or(&DataType::Control);
        spawn_port(
            commands,
            SpawnPortParams {
                asset_server,
                parent,
                pin_id: &port_def.name,
                data_type: *primary_type,
                is_input: false,
                is_required: port_def.required.is_mandatory(),
                documentation: &port_def.documentation,
                node_id,
            },
        );
    }
}

/// Spawns a port UI element with the given properties.
pub fn spawn_port(commands: &mut Commands, params: SpawnPortParams) {
    let color = get_port_color(params.data_type);
    let font = params.asset_server.load(Theme::font_mono());

    let wrapper_entity = commands
        .spawn((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                margin: UiRect::all(Val::Px(PORT_ROW_MARGIN_PX)),
                height: Val::Px(PORT_ROW_HEIGHT_PX), // Rigid port height
                overflow: Overflow::visible(), // visible() so Bevy 0.19 picking is not clipped
                column_gap: Val::Px(PORT_LABEL_COLUMN_GAP_PX),
                ..default()
            },
            Interaction::default(),
            Transform::default(),
            GlobalTransform::default(),
            Port {
                node_id: params.node_id,
                pin_id: params.pin_id.to_string(),
                data_type: params.data_type,
                is_input: params.is_input,
            },
        ))
        .id();
    if params.is_required {
        commands.entity(wrapper_entity).insert(RequiredPort);
    }

    commands.entity(params.parent).add_child(wrapper_entity);

    if params.is_input {
        spawn_input_layout(
            commands,
            wrapper_entity,
            params.pin_id,
            color,
            &font,
            params.data_type,
        );
    } else {
        spawn_output_layout(
            commands,
            wrapper_entity,
            params.pin_id,
            color,
            &font,
            params.data_type,
        );
    }
}

fn spawn_input_layout(
    commands: &mut Commands,
    wrapper_entity: Entity,
    pin_id: &str,
    color: Color,
    font: &Handle<Font>,
    _: DataType,
) {
    commands.entity(wrapper_entity).with_children(|wrapper| {
        // Wrapper (Touch-Friendly Hit Box + Recessed Hardware Jack Socket)
        wrapper
            .spawn((
                Node {
                    width: Val::Px(PORT_HITBOX_SIZE_PX),
                    height: Val::Px(PORT_HITBOX_SIZE_PX),
                    overflow: Overflow::visible(), // visible() so Bevy 0.19 picking is not clipped
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    margin: UiRect::right(Val::Px(PORT_HITBOX_RIGHT_MARGIN_PX)),
                    ..default()
                },
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                GlobalZIndex(PORT_SOCKET_Z_INDEX),
                Transform::default(),
                GlobalTransform::default(),
            ))
            .with_children(|hitbox| {
                hitbox
                    .spawn((
                        Node {
                            width: Val::Px(PORT_SOCKET_SIZE_PX),
                            height: Val::Px(PORT_SOCKET_SIZE_PX),
                            border: UiRect::all(Val::Px(PORT_SOCKET_BORDER_PX)),
                            border_radius: BorderRadius::all(Val::Percent(
                                PORT_SOCKET_RADIUS_PERCENT,
                            )),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(color),
                        BorderColor::all(PORT_SOCKET_RIM_COLOR),
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                        PortCircle,
                        Transform::default(),
                        GlobalTransform::default(),
                    ))
                    .with_children(|socket| {
                        socket.spawn((
                            Node {
                                width: Val::Px(PORT_SOCKET_BORE_SIZE_PX),
                                height: Val::Px(PORT_SOCKET_BORE_SIZE_PX),
                                border_radius: BorderRadius::all(Val::Percent(
                                    PORT_SOCKET_RADIUS_PERCENT,
                                )),
                                ..default()
                            },
                            BackgroundColor(PORT_SOCKET_BORE_COLOR),
                            PortBore,
                            Pickable::IGNORE,
                            bevy::ui::FocusPolicy::Pass,
                        ));
                    });
            });

        // Label
        wrapper.spawn((
            Text::new(pin_id),
            TextFont {
                font: bevy::text::FontSource::Handle(font.clone()),
                font_size: bevy::text::FontSize::Px(PORT_LABEL_FONT_SIZE_PX),
                ..default()
            },
            TextLayout::no_wrap(),
            TextColor(Theme::INK_PRIMARY),
            PortLabel,
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Node {
                flex_shrink: 0.0,
                ..default()
            },
        ));
    });
}

fn spawn_output_layout(
    commands: &mut Commands,
    wrapper_entity: Entity,
    pin_id: &str,
    color: Color,
    font: &Handle<Font>,
    _: DataType,
) {
    commands.entity(wrapper_entity).with_children(|wrapper| {
        // Label
        wrapper.spawn((
            Text::new(pin_id),
            TextFont {
                font: bevy::text::FontSource::Handle(font.clone()),
                font_size: bevy::text::FontSize::Px(PORT_LABEL_FONT_SIZE_PX),
                ..default()
            },
            TextLayout::no_wrap(),
            TextColor(Theme::INK_PRIMARY),
            PortLabel,
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Node {
                flex_shrink: 0.0,
                ..default()
            },
        ));

        // Wrapper (Touch-Friendly Hit Box + Recessed Hardware Jack Socket)
        wrapper
            .spawn((
                Node {
                    width: Val::Px(PORT_HITBOX_SIZE_PX),
                    height: Val::Px(PORT_HITBOX_SIZE_PX),
                    overflow: Overflow::visible(), // visible() so Bevy 0.19 picking is not clipped
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    margin: UiRect::right(Val::Px(PORT_HITBOX_RIGHT_MARGIN_PX)),
                    ..default()
                },
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                GlobalZIndex(PORT_SOCKET_Z_INDEX),
                Transform::default(),
                GlobalTransform::default(),
            ))
            .with_children(|hitbox| {
                hitbox
                    .spawn((
                        Node {
                            width: Val::Px(PORT_SOCKET_SIZE_PX),
                            height: Val::Px(PORT_SOCKET_SIZE_PX),
                            border: UiRect::all(Val::Px(PORT_SOCKET_BORDER_PX)),
                            border_radius: BorderRadius::all(Val::Percent(
                                PORT_SOCKET_RADIUS_PERCENT,
                            )),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(color),
                        BorderColor::all(PORT_SOCKET_RIM_COLOR),
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                        PortCircle,
                        Transform::default(),
                        GlobalTransform::default(),
                    ))
                    .with_children(|socket| {
                        socket.spawn((
                            Node {
                                width: Val::Px(PORT_SOCKET_BORE_SIZE_PX),
                                height: Val::Px(PORT_SOCKET_BORE_SIZE_PX),
                                border_radius: BorderRadius::all(Val::Percent(
                                    PORT_SOCKET_RADIUS_PERCENT,
                                )),
                                ..default()
                            },
                            BackgroundColor(PORT_SOCKET_BORE_COLOR),
                            PortBore,
                            Pickable::IGNORE,
                            bevy::ui::FocusPolicy::Pass,
                        ));
                    });
            });
    });
}

pub(crate) const fn get_port_color(data_type: DataType) -> Color {
    match data_type {
        DataType::Audio => Theme::PORT_AUDIO,
        DataType::Midi => Theme::PORT_MIDI,
        DataType::Control => Theme::PORT_CONTROL,
        DataType::Any | DataType::Asset | DataType::MemoryBuffer => Theme::WIRE_DEFAULT,
        DataType::Automation => Theme::WIRE_CONTROL,
    }
}

/// Hydrates newly added ports with their parent `NodeId` and despawns orphaned rootless ports.
pub fn hydrate_ports(
    mut commands: Commands,
    mut ports: Query<(Entity, &mut Port, Option<&ChildOf>), Added<Port>>,
    node_query: Query<&NodeId>,
    parent_query: Query<&ChildOf>,
) {
    for (entity, mut port, opt_parent) in &mut ports {
        let Some(parent) = opt_parent else {
            commands.entity(entity).try_despawn();
            continue;
        };
        if port.node_id == NodeId(uuid::Uuid::nil()) {
            let mut current = parent.0;
            let mut found = false;

            // Traverse up until we find a NodeId or hit the root (no parent)
            loop {
                if let Ok(node_id) = node_query.get(current) {
                    port.node_id = *node_id;
                    found = true;
                    break;
                }
                if let Ok(next_parent) = parent_query.get(current) {
                    current = next_parent.0;
                } else {
                    break; // Reached root or entity without parent
                }
            }

            if !found {
                warn!(
                    "Despawning orphaned port {:?} ({:?}) - Parent NodeId not found in ancestors",
                    entity, port.pin_id
                );
                commands.entity(entity).try_despawn();
            }
        }
    }
}

/// Maximum parent traversal depth from circle to port wrapper.
const PORT_CIRCLE_MAX_DEPTH: usize = 3;

/// Updates the background color of ports to highlight valid connection targets.
pub fn update_port_highlights(
    port_query: Query<(Entity, &Port)>,
    mut bg_query: Query<&mut BackgroundColor>,
    circle_query: Query<(Entity, &ChildOf), With<PortCircle>>,
    added_circles: Query<(), Added<PortCircle>>,
    interaction_state: Res<crate::ui::interaction::InteractionState>,
    parent_query: Query<&ChildOf>,
    mut was_dragging: Local<bool>,
) {
    let mode = &interaction_state.mode;

    let dragging_from = matches!(
        mode,
        crate::ui::interaction::InteractionMode::DraggingWire { .. }
            | crate::ui::interaction::InteractionMode::WiringPending { .. }
    );

    if !dragging_from && !*was_dragging && added_circles.is_empty() {
        return;
    }
    *was_dragging = dragging_from;

    if dragging_from {
        let (src_id, src_pin) = extract_wire_source(mode);
        let (source_type, source_is_input) = get_source_port_info(&port_query, src_id, src_pin);
        highlight_port_circles_active(
            &circle_query,
            &port_query,
            &parent_query,
            &mut bg_query,
            (source_type, source_is_input),
            src_id,
            src_pin,
        );
    } else {
        reset_port_circle_colors(&circle_query, &port_query, &parent_query, &mut bg_query);
    }
}

const fn extract_wire_source(
    mode: &crate::ui::interaction::InteractionMode,
) -> (Option<NodeId>, Option<&String>) {
    match mode {
        crate::ui::interaction::InteractionMode::DraggingWire {
            source_node,
            source_pin,
            ..
        }
        | crate::ui::interaction::InteractionMode::WiringPending {
            source_node,
            source_pin,
            ..
        } => (Some(*source_node), Some(source_pin)),
        _ => (None, None),
    }
}

fn get_source_port_info(
    port_query: &Query<(Entity, &Port)>,
    src_id: Option<NodeId>,
    src_pin: Option<&String>,
) -> (DataType, bool) {
    if let (Some(sid), Some(spin)) = (src_id, src_pin) {
        for (_, port) in port_query {
            if port.node_id == sid && &port.pin_id == spin {
                return (port.data_type, port.is_input);
            }
        }
    }
    (DataType::Any, false)
}

fn find_port_for_circle<'a>(
    circle_parent: Entity,
    port_query: &'a Query<(Entity, &Port)>,
    parent_query: &Query<&ChildOf>,
) -> Option<&'a Port> {
    let mut current = circle_parent;
    for _ in 0..PORT_CIRCLE_MAX_DEPTH {
        if let Ok((_, port)) = port_query.get(current) {
            return Some(port);
        }
        if let Ok(next_parent) = parent_query.get(current) {
            current = next_parent.0;
        } else {
            break;
        }
    }
    None
}

fn highlight_port_circles_active(
    circle_query: &Query<(Entity, &ChildOf), With<PortCircle>>,
    port_query: &Query<(Entity, &Port)>,
    parent_query: &Query<&ChildOf>,
    bg_query: &mut Query<&mut BackgroundColor>,
    (source_type, source_is_input): (DataType, bool),
    src_id: Option<NodeId>,
    src_pin: Option<&String>,
) {
    for (circle_entity, circle_parent) in circle_query {
        let Some(port) = find_port_for_circle(circle_parent.0, port_query, parent_query) else {
            continue;
        };
        let Ok(mut bg) = bg_query.get_mut(circle_entity) else {
            continue;
        };

        let is_source = src_id.is_some_and(|sid| port.node_id == sid)
            && src_pin.is_some_and(|spin| &port.pin_id == spin);
        let target_color = if is_source {
            get_port_color(port.data_type)
        } else if let (Some(sid), Some(spin)) = (src_id, src_pin) {
            let source_dir = if source_is_input {
                crate::ui::interaction::PortDirection::Input
            } else {
                crate::ui::interaction::PortDirection::Output
            };
            let cand_dir = if port.is_input {
                crate::ui::interaction::PortDirection::Input
            } else {
                crate::ui::interaction::PortDirection::Output
            };
            let compatible = matches!(
                crate::ui::interaction::connection_rules::validate_port_endpoints(
                    crate::ui::interaction::connection_rules::PortEndpointSpec {
                        node_id: sid,
                        pin_id: spin,
                        data_type: source_type,
                        direction: source_dir,
                    },
                    crate::ui::interaction::connection_rules::PortEndpointSpec {
                        node_id: port.node_id,
                        pin_id: &port.pin_id,
                        data_type: port.data_type,
                        direction: cand_dir,
                    },
                ),
                Ok(())
            );
            if compatible {
                Color::WHITE
            } else {
                get_port_color(port.data_type).with_alpha(PORT_INCOMPATIBLE_ALPHA)
            }
        } else {
            get_port_color(port.data_type).with_alpha(PORT_INCOMPATIBLE_ALPHA)
        };
        if bg.0 != target_color {
            bg.0 = target_color;
        }
    }
}

/// Alpha applied to incompatible ports during an active wire drag.
const PORT_INCOMPATIBLE_ALPHA: f32 = 0.3;

fn reset_port_circle_colors(
    circle_query: &Query<(Entity, &ChildOf), With<PortCircle>>,
    port_query: &Query<(Entity, &Port)>,
    parent_query: &Query<&ChildOf>,
    bg_query: &mut Query<&mut BackgroundColor>,
) {
    for (circle_entity, circle_parent) in circle_query {
        if let Some(port) = find_port_for_circle(circle_parent.0, port_query, parent_query)
            && let Ok(mut bg) = bg_query.get_mut(circle_entity)
        {
            let target_color = get_port_color(port.data_type);
            if bg.0 != target_color {
                bg.0 = target_color;
            }
        }
    }
}

pub(crate) const fn map_core_data_type(t: PortDataType) -> DataType {
    match t {
        PortDataType::Audio => DataType::Audio,
        PortDataType::Midi => DataType::Midi,
        PortDataType::Control => DataType::Control,
    }
}

fn resolve_ancestor_node_id(
    entity: Entity,
    node_query: &Query<&NodeId>,
    parent_query: &Query<&ChildOf>,
) -> NodeId {
    let mut current = entity;
    while let Ok(parent) = parent_query.get(current) {
        current = parent.0;
        if let Ok(node_id) = node_query.get(current) {
            return *node_id;
        }
    }
    NodeId(uuid::Uuid::nil())
}

type AddedInputPortsQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static InputPort), (Added<InputPort>, Without<Port>)>;
type AddedOutputPortsQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static OutputPort), (Added<OutputPort>, Without<Port>)>;

/// System to automatically spawn visual UI for logical `InputPort` and `OutputPort` components.
pub fn sync_port_ui(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    q_inputs: AddedInputPortsQuery,
    q_outputs: AddedOutputPortsQuery,
    node_query: Query<&NodeId>,
    parent_query: Query<&ChildOf>,
) {
    if q_inputs.is_empty() && q_outputs.is_empty() {
        return;
    }
    let font = asset_server.load(Theme::font_mono());

    for (entity, input) in &q_inputs {
        if parent_query.get(entity).is_err() {
            commands.entity(entity).try_despawn();
            continue;
        }
        let dtype = map_core_data_type(input.data_type);
        let color = get_port_color(dtype);
        let node_id = resolve_ancestor_node_id(entity, &node_query, &parent_query);

        // Add styling to the InputPort entity itself to act as the wrapper
        commands.entity(entity).insert((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                margin: UiRect::all(Val::Px(PORT_ROW_MARGIN_PX)),
                height: Val::Px(PORT_ROW_HEIGHT_PX),
                overflow: Overflow::visible(), // visible() so Bevy 0.19 picking is not clipped
                column_gap: Val::Px(PORT_LABEL_COLUMN_GAP_PX),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Interaction::default(),
            Port {
                node_id,
                pin_id: input.name.clone(),
                data_type: dtype,
                is_input: true,
            },
        ));

        spawn_input_layout(&mut commands, entity, &input.name, color, &font, dtype);
    }

    for (entity, output) in &q_outputs {
        if parent_query.get(entity).is_err() {
            commands.entity(entity).try_despawn();
            continue;
        }
        let dtype = map_core_data_type(output.data_type);
        let color = get_port_color(dtype);
        let node_id = resolve_ancestor_node_id(entity, &node_query, &parent_query);

        // Add styling to the OutputPort entity itself to act as the wrapper
        commands.entity(entity).insert((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                margin: UiRect::all(Val::Px(PORT_ROW_MARGIN_PX)),
                height: Val::Px(PORT_ROW_HEIGHT_PX),
                overflow: Overflow::visible(), // visible() so Bevy 0.19 picking is not clipped
                column_gap: Val::Px(PORT_LABEL_COLUMN_GAP_PX),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Interaction::default(),
            Port {
                node_id,
                pin_id: output.name.clone(),
                data_type: dtype,
                is_input: false,
            },
        ));

        spawn_output_layout(&mut commands, entity, &output.name, color, &font, dtype);
    }
}

/// Recessed open-socket fill for unplugged 3.5mm hardware jacks.
const PORT_UNPLUGGED_FILL_COLOR: Color = Color::srgb(0.11, 0.12, 0.15);
/// Deep open-hole color for unplugged 3.5mm jack bores.
const PORT_UNPLUGGED_BORE_COLOR: Color = Color::srgb(0.03, 0.04, 0.05);
/// Brushed metallic center pin tip for plugged-in cables that are currently idle/silent.
const PORT_PLUGGED_IDLE_PIN_COLOR: Color = Color::srgb(0.76, 0.79, 0.84);
/// Crisp luminous center pin tip for plugged-in cables actively carrying live signal.
const PORT_PLUGGED_LIVE_PIN_COLOR: Color = Color::srgb(0.98, 0.99, 1.0);
/// Outer ring thickness on open unplugged jacks so signal color stays readable at a glance.
const PORT_UNPLUGGED_BORDER_PX: f32 = 2.0;
/// Highlighted ring thickness on ports connected to a selected node or hovered port.
const PORT_SPOTLIGHT_BORDER_PX: f32 = 2.5;
/// Expanded socket diameter on spotlighted connected endpoints (both local and remote partner).
const PORT_SPOTLIGHT_SIZE_PX: f32 = 17.0;
/// Inner bore diameter for open unplugged sockets.
const PORT_UNPLUGGED_BORE_SIZE_PX: f32 = 6.5;
/// Center pin diameter for seated plugged jacks.
const PORT_PLUGGED_PIN_SIZE_PX: f32 = 5.0;
/// Live cable RMS threshold illuminating a plugged jack's center tip.
const PORT_LIVE_SIGNAL_THRESHOLD: f32 = 0.02;

/// Reusable scratch state for zero-allocation [`sync_port_connection_visuals`].
#[derive(Debug, Default)]
pub struct PortConnectionScratch {
    selected_ids: std::collections::HashSet<NodeId>,
}

/// Computes `(is_plugged, is_live, is_spotlight)` for `port` with zero heap allocations.
fn inspect_port_wire_status(
    port: &Port,
    wires: &[crate::audio::graph::Wire],
    cables_q: &Query<&crate::ui::widgets::cables_3d::Cable3d>,
    selected_ids: &std::collections::HashSet<NodeId>,
    hovered_port: Option<(NodeId, &str)>,
) -> (bool, bool, bool) {
    let mut plugged = false;
    let mut live = false;
    let mut spotlight =
        hovered_port.is_some_and(|(hn, hp)| hn == port.node_id && hp == port.pin_id);

    for wire in wires {
        let matches_port = if port.is_input {
            wire.target_node == port.node_id && wire.target_pin == port.pin_id
        } else {
            wire.source_node == port.node_id && wire.source_pin == port.pin_id
        };
        if !matches_port {
            continue;
        }
        plugged = true;
        if !spotlight {
            let wire_hovered = hovered_port.is_some_and(|(hn, hp)| {
                (wire.source_node == hn && wire.source_pin == hp)
                    || (wire.target_node == hn && wire.target_pin == hp)
            });
            let wire_selected = selected_ids.contains(&wire.source_node)
                || selected_ids.contains(&wire.target_node);
            spotlight = wire_hovered || wire_selected;
        }
        if !live {
            live = cables_q.iter().any(|c| {
                !c.is_drag
                    && c.rms_level.is_finite()
                    && c.rms_level >= PORT_LIVE_SIGNAL_THRESHOLD
                    && c.source_node == Some(wire.source_node)
                    && c.target_node == Some(wire.target_node)
                    && c.source_pin.as_deref() == Some(wire.source_pin.as_str())
                    && c.target_pin.as_deref() == Some(wire.target_pin.as_str())
            });
        }
    }
    (plugged, live, spotlight)
}

type PortSocketVisualQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static ChildOf,
        &'static mut Node,
        &'static mut BackgroundColor,
        &'static mut BorderColor,
        Option<&'static Children>,
    ),
    (With<PortCircle>, Without<PortBore>),
>;

type PortBoreVisualQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Node, &'static mut BackgroundColor),
    (With<PortBore>, Without<PortCircle>),
>;

type PortLabelVisualQuery<'w, 's> = Query<
    'w,
    's,
    (&'static ChildOf, &'static mut TextColor),
    (With<PortLabel>, Without<PortCircle>, Without<PortBore>),
>;

type PortConnectionContext<'w, 's> = (
    Option<Res<'w, crate::audio::graph::AudioGraph>>,
    Option<Res<'w, crate::ui::interaction::InteractionState>>,
    Option<Res<'w, crate::ui::theme::WorkspaceThemeMode>>,
    Query<'w, 's, &'static NodeId, With<crate::ui::widgets::Selected>>,
    Query<'w, 's, &'static crate::ui::widgets::cables_3d::Cable3d>,
);

/// Updates 3.5mm port jacks so plugged vs. empty sockets, remote partner endpoints of selected
/// nodes / hovered ports, and live flowing signal tips are unmistakably clear in every cable mode.
pub fn sync_port_connection_visuals(
    (graph_opt, interaction_opt, theme_opt, selected_q, cables_q): PortConnectionContext,
    port_query: Query<(Entity, &Port)>,
    parent_query: Query<&ChildOf>,
    mut socket_q: PortSocketVisualQuery,
    mut bore_q: PortBoreVisualQuery,
    mut label_q: PortLabelVisualQuery,
    mut scratch: Local<PortConnectionScratch>,
) {
    let Some(graph) = graph_opt else {
        return;
    };
    let dragging_wire = interaction_opt.as_deref().is_some_and(|is| {
        matches!(
            is.mode,
            crate::ui::interaction::InteractionMode::DraggingWire { .. }
                | crate::ui::interaction::InteractionMode::WiringPending { .. }
        )
    });
    if dragging_wire {
        return;
    }

    let mode = crate::ui::theme::WorkspaceThemeMode::resolve(theme_opt.as_deref());
    let palette = mode.palette();
    let hovered_port = interaction_opt
        .as_deref()
        .and_then(|is| is.hovered_port.as_ref())
        .map(|(nid, pin)| (*nid, pin.as_str()));

    scratch.selected_ids.clear();
    for nid in &selected_q {
        scratch.selected_ids.insert(*nid);
    }

    let spotlight_rim = if hovered_port.is_some() {
        Theme::ACCENT_PRIMARY
    } else if mode.is_dark() {
        Color::WHITE
    } else {
        Theme::INK_PRIMARY
    };

    for (circle_parent, mut node, mut bg, mut border, children_opt) in &mut socket_q {
        let Some(port) = find_port_for_circle(circle_parent.0, &port_query, &parent_query) else {
            continue;
        };
        let port_color = get_port_color(port.data_type);
        let (is_plugged, is_live, is_spotlight) = inspect_port_wire_status(
            port,
            &graph.wires,
            &cables_q,
            &scratch.selected_ids,
            hovered_port,
        );
        let plugged_state = is_plugged.then_some(is_live);

        let (want_size, want_border_px, want_bg, want_rim, want_bore_sz, want_bore_col) =
            match (plugged_state, is_spotlight) {
                (Some(is_live), true) => (
                    PORT_SPOTLIGHT_SIZE_PX,
                    PORT_SPOTLIGHT_BORDER_PX,
                    port_color,
                    spotlight_rim,
                    PORT_SOCKET_BORE_SIZE_PX,
                    if is_live {
                        PORT_PLUGGED_LIVE_PIN_COLOR
                    } else {
                        Color::WHITE
                    },
                ),
                (Some(is_live), false) => (
                    PORT_SOCKET_SIZE_PX,
                    PORT_SOCKET_BORDER_PX,
                    port_color,
                    PORT_SOCKET_RIM_COLOR,
                    PORT_PLUGGED_PIN_SIZE_PX,
                    if is_live {
                        PORT_PLUGGED_LIVE_PIN_COLOR
                    } else {
                        PORT_PLUGGED_IDLE_PIN_COLOR
                    },
                ),
                (None, true) => (
                    PORT_SPOTLIGHT_SIZE_PX,
                    PORT_UNPLUGGED_BORDER_PX,
                    PORT_UNPLUGGED_FILL_COLOR,
                    Theme::ACCENT_PRIMARY,
                    PORT_UNPLUGGED_BORE_SIZE_PX,
                    PORT_UNPLUGGED_BORE_COLOR,
                ),
                (None, false) => (
                    PORT_SOCKET_SIZE_PX,
                    PORT_UNPLUGGED_BORDER_PX,
                    PORT_UNPLUGGED_FILL_COLOR,
                    port_color,
                    PORT_UNPLUGGED_BORE_SIZE_PX,
                    PORT_UNPLUGGED_BORE_COLOR,
                ),
            };

        let size_val = Val::Px(want_size);
        let border_rect = UiRect::all(Val::Px(want_border_px));
        if node.width != size_val || node.height != size_val || node.border != border_rect {
            node.width = size_val;
            node.height = size_val;
            node.border = border_rect;
        }
        if bg.0 != want_bg {
            bg.0 = want_bg;
        }
        let target_border = BorderColor::all(want_rim);
        if *border != target_border {
            *border = target_border;
        }
        if let Some(children) = children_opt {
            let bore_val = Val::Px(want_bore_sz);
            for child in children.iter() {
                if let Ok((mut bnode, mut bbg)) = bore_q.get_mut(child) {
                    if bnode.width != bore_val || bnode.height != bore_val {
                        bnode.width = bore_val;
                        bnode.height = bore_val;
                    }
                    if bbg.0 != want_bore_col {
                        bbg.0 = want_bore_col;
                    }
                }
            }
        }
    }

    for (label_parent, mut tc) in &mut label_q {
        let Ok((_, port)) = port_query.get(label_parent.0) else {
            continue;
        };
        let (plugged, _, spotlight) = inspect_port_wire_status(
            port,
            &graph.wires,
            &cables_q,
            &scratch.selected_ids,
            hovered_port,
        );
        let want_ink = if plugged || spotlight {
            palette.ink_primary
        } else {
            palette.ink_secondary
        };
        if tc.0 != want_ink {
            tc.0 = want_ink;
        }
    }
}

/// Plugin for managing ports.
#[derive(Debug)]
pub struct PortPlugin;

impl Plugin for PortPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<RequiredPort>();
        app.add_systems(
            Update,
            (
                sync_port_ui,
                ApplyDeferred,
                hydrate_ports,
                update_port_highlights,
                sync_port_connection_visuals,
            )
                .chain(),
        );
        app.add_systems(
            PostUpdate,
            (sync_port_ui, ApplyDeferred, hydrate_ports)
                .chain()
                .before(bevy::ui::UiSystems::Layout),
        );
    }
}
