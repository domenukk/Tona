use audio_engine::data_model::SequencerState;
use bevy::prelude::{ChildOf, *};

use super::UniversalSequencerPortState;
use crate::{
    audio::{
        backend::{AudioBackend, AudioCommand},
        graph::{AudioGraph, NodeId},
    },
    ui::widgets::node::NodeOutputContainer,
};

/// Input pin prefix for per-track sequence length modulation (`length_in_*`).
pub const LENGTH_INPUT_PORT_PREFIX: &str = "length_in_";
/// Input pin prefix for per-track pattern selection modulation (`pattern_in_*`).
pub const PATTERN_INPUT_PORT_PREFIX: &str = "pattern_in_";

/// Per-track input port prefixes recognized by `Universal Sequencer`.
const SEQUENCER_INPUT_PORT_PREFIXES: [&str; 2] =
    [LENGTH_INPUT_PORT_PREFIX, PATTERN_INPUT_PORT_PREFIX];

/// Generic CV output port prefix used for data-type inference and ordering.
pub const CV_PORT_PREFIX: &str = "cv";
/// Generic MIDI output port prefix used for data-type inference.
pub const MIDI_PORT_PREFIX: &str = "midi";
/// Legacy event-stream output pin name treated as a MIDI port.
pub const EVENTS_PORT_NAME: &str = "events";

/// Canonical per-track MIDI output port prefix (`midi_out_*`).
pub const MIDI_OUT_PORT_PREFIX: &str = "midi_out_";
/// Legacy per-track drum MIDI output port prefix (`midi_drums_*`).
pub const MIDI_DRUMS_PORT_PREFIX: &str = "midi_drums_";
/// Legacy per-track synth MIDI output port prefix (`midi_synth_*`).
pub const MIDI_SYNTH_PORT_PREFIX: &str = "midi_synth_";
/// Primary per-track CV output port prefix (`cv1_out_*`).
pub const CV1_OUT_PORT_PREFIX: &str = "cv1_out_";
/// Secondary per-track CV output port prefix (`cv2_out_*`).
pub const CV2_OUT_PORT_PREFIX: &str = "cv2_out_";

/// Sentinel index when no sequencer output port is connected.
const NO_CONNECTED_PORT_INDEX: isize = -1;
/// Offset added to `max_out_idx` to compute total target port count (`max_idx + 1` active + `1` spare).
const SPARE_PORT_COUNT_OFFSET: isize = 2;
/// Fallback 0-based track index for the spare `cv1_out_*` port.
const DEFAULT_SPARE_CV1_TRACK_INDEX: usize = 0;
/// Minimum non-negative track index.
const MIN_TRACK_INDEX: isize = 0;

#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct DynamicPortQueries<'w, 's> {
    pub parent: Query<'w, 's, &'static ChildOf>,
    pub node_id: Query<'w, 's, &'static NodeId>,
    pub children: Query<'w, 's, &'static Children>,
    pub output_container: Query<'w, 's, Entity, With<NodeOutputContainer>>,
    pub node_definition: Query<'w, 's, &'static mut crate::audio::graph::NodeDefinitionComponent>,
}

/// Extracts a 0-based track lane index from a `Universal Sequencer` per-track input pin name (`length_in_*` or `pattern_in_*`).
#[must_use]
pub fn extract_sequencer_input_lane(name: &str) -> Option<usize> {
    for prefix in SEQUENCER_INPUT_PORT_PREFIXES {
        if let Some(rest) = name.strip_prefix(prefix)
            && let Ok(lane) = rest.parse::<usize>()
        {
            return Some(lane);
        }
    }
    None
}

/// Extracts the 0-based compact overview row index (`0..MAX_COMPACT_TRACK_ROWS`) for a sequencer output pin.
#[must_use]
pub fn extract_compact_track_row_from_pin(pin: &str) -> Option<usize> {
    if let Some(rest) = pin
        .strip_prefix(MIDI_OUT_PORT_PREFIX)
        .or_else(|| pin.strip_prefix(MIDI_DRUMS_PORT_PREFIX))
        .or_else(|| pin.strip_prefix(CV1_OUT_PORT_PREFIX))
        .or_else(|| pin.strip_prefix(CV2_OUT_PORT_PREFIX))
    {
        return match rest.parse::<usize>() {
            Ok(idx) => Some(idx),
            Err(err) => {
                debug!("Ignoring non-numeric sequencer pin suffix '{rest}': {err}");
                None
            }
        };
    }
    if let Some(rest) = pin.strip_prefix(MIDI_SYNTH_PORT_PREFIX) {
        return match rest.parse::<usize>() {
            Ok(idx) => Some(idx + 1),
            Err(err) => {
                debug!("Ignoring non-numeric sequencer synth pin suffix '{rest}': {err}");
                None
            }
        };
    }
    None
}

/// Computes the visible compact track row count (`1..=8`) from active `AudioGraph` wires.
///
/// Aligns sequencer lanes 1:1 with connected ports and grows/shrinks as cables change.
#[must_use]
pub fn compute_compact_visible_track_rows(audio_graph: &AudioGraph, node_id: NodeId) -> usize {
    use super::components::{MAX_COMPACT_TRACK_ROWS, MIN_COMPACT_TRACK_ROWS};

    let mut distinct_midi_pins = std::collections::HashSet::<&str>::new();
    let mut highest_track: Option<usize> = None;
    for w in &audio_graph.wires {
        if w.source_node != node_id {
            continue;
        }
        let pin = w.source_pin.as_str();
        if pin.starts_with(MIDI_PORT_PREFIX) || pin == EVENTS_PORT_NAME {
            distinct_midi_pins.insert(pin);
        }
        if let Some(row) = extract_compact_track_row_from_pin(pin) {
            highest_track = Some(highest_track.map_or(row, |prev| prev.max(row)));
        }
    }
    let by_index = highest_track.map_or(0, |m| m + 1);
    let desired = by_index.max(distinct_midi_pins.len());
    desired.clamp(MIN_COMPACT_TRACK_ROWS, MAX_COMPACT_TRACK_ROWS)
}

struct NodeConnectionInfo {
    max_out_idx: isize,
    cv1_connected: std::collections::HashSet<isize>,
    cv2_active_set: std::collections::HashSet<isize>,
    /// Exact names of every sequencer output pin referenced by a wire.
    ///
    /// This includes legacy aliases (e.g. `midi_synth_0`, `midi_drums_0`,
    /// `events`) which the audio engine understands but which are not part of
    /// the canonical `midi_out_*` / `cv*_out_*` naming spawned below. Tracking
    /// them lets us spawn a matching UI port so cables anchor to the real port
    /// circle instead of falling back to an approximate node-relative offset.
    connected_pins: std::collections::HashSet<String>,
}

impl Default for NodeConnectionInfo {
    fn default() -> Self {
        Self {
            max_out_idx: NO_CONNECTED_PORT_INDEX,
            cv1_connected: std::collections::HashSet::new(),
            cv2_active_set: std::collections::HashSet::new(),
            connected_pins: std::collections::HashSet::new(),
        }
    }
}

/// Infers the port data type for a sequencer output pin from its name prefix.
fn infer_port_data_type(pin: &str) -> crate::modules::core::PortDataType {
    use crate::modules::core::PortDataType;
    if pin.starts_with(CV_PORT_PREFIX) {
        PortDataType::Control
    } else if pin.starts_with(MIDI_PORT_PREFIX) || pin == EVENTS_PORT_NAME {
        PortDataType::Midi
    } else {
        // Dynamic automation targets are control-rate signals.
        PortDataType::Control
    }
}

/// Output port name prefixes for sequencer tracks.
const SEQUENCER_PORT_PREFIXES: &[&str] = &[
    MIDI_OUT_PORT_PREFIX,
    MIDI_DRUMS_PORT_PREFIX,
    MIDI_SYNTH_PORT_PREFIX,
    CV1_OUT_PORT_PREFIX,
    CV2_OUT_PORT_PREFIX,
];

/// Analyzes the audio graph to determine which sequencer output ports are connected.
fn build_connection_info(
    audio_graph: &AudioGraph,
    active_drag: Option<(NodeId, &str)>,
    detached_anchor: Option<(NodeId, &str)>,
) -> std::collections::HashMap<NodeId, NodeConnectionInfo> {
    let mut connection_info: std::collections::HashMap<NodeId, NodeConnectionInfo> =
        std::collections::HashMap::new();

    let mut record_pin = |node: NodeId, pin: &str| {
        let Some((prefix, idx)) = SEQUENCER_PORT_PREFIXES.iter().find_map(|&p| {
            pin.strip_prefix(p)
                .and_then(|r| match r.parse::<isize>() {
                    Ok(idx) => Some(idx),
                    Err(e) => {
                        debug!("Failed to parse port suffix '{r}' as isize: {e}");
                        None
                    }
                })
                .map(|idx| (p, idx))
        }) else {
            return;
        };

        let info = connection_info.entry(node).or_default();
        info.max_out_idx = info.max_out_idx.max(idx);
        info.connected_pins.insert(pin.to_string());
        if prefix == CV1_OUT_PORT_PREFIX {
            info.cv1_connected.insert(idx);
        }
        if prefix == CV2_OUT_PORT_PREFIX {
            info.cv2_active_set.insert(idx);
        }
    };

    for wire in &audio_graph.wires {
        record_pin(wire.source_node, &wire.source_pin);
    }
    for (drag_node, drag_pin) in [active_drag, detached_anchor].into_iter().flatten() {
        record_pin(drag_node, drag_pin);
    }

    connection_info
}

/// Computes the $N+1$ grow-on-demand output ports for a `Universal Sequencer`:
/// - All $N$ currently connected pins (`info.connected_pins`, including legacy aliases
///   such as `midi_drums_0` / `midi_synth_0` / `events`).
/// - Exactly **1** spare unattached MIDI output port (`midi_out_{spare_midi_idx}`).
/// - Exactly **1** spare unattached `cv1_out_{spare_cv1_idx}` port, plus `cv2_out_{i}`
///   for any track `i` whose `cv1_out_{i}` port is already connected.
fn compute_sequencer_output_ports(
    target_count: usize,
    info: &NodeConnectionInfo,
) -> Vec<(String, crate::modules::core::PortDataType)> {
    let mut ports_to_spawn: Vec<String> = info.connected_pins.iter().cloned().collect();
    let mut spawned_set: std::collections::HashSet<String> =
        info.connected_pins.iter().cloned().collect();

    // +1 spare MIDI output port for the next unassigned track
    let spare_midi_idx = target_count.saturating_sub(1);
    let spare_midi_name = format!("{MIDI_OUT_PORT_PREFIX}{spare_midi_idx}");
    if spawned_set.insert(spare_midi_name.clone()) {
        ports_to_spawn.push(spare_midi_name);
    }

    // +1 spare CV1 output port at the lowest track index without an active CV1 wire
    let spare_cv1_idx = (0..=target_count)
        .find(|&i| !info.cv1_connected.contains(&(i as isize)))
        .unwrap_or(DEFAULT_SPARE_CV1_TRACK_INDEX);
    let spare_cv1_name = format!("{CV1_OUT_PORT_PREFIX}{spare_cv1_idx}");
    if spawned_set.insert(spare_cv1_name.clone()) {
        ports_to_spawn.push(spare_cv1_name);
    }

    // Conditional CV2 output port: exposed on tracks where CV1 is connected
    let mut cv1_tracks: Vec<isize> = info.cv1_connected.iter().copied().collect();
    cv1_tracks.sort_unstable();
    for i in cv1_tracks {
        if i >= MIN_TRACK_INDEX {
            let cv2_name = format!("{CV2_OUT_PORT_PREFIX}{i}");
            if spawned_set.insert(cv2_name.clone()) {
                ports_to_spawn.push(cv2_name);
            }
        }
    }

    ports_to_spawn.sort();
    ports_to_spawn
        .into_iter()
        .map(|pin| {
            let dt = infer_port_data_type(&pin);
            (pin, dt)
        })
        .collect()
}

/// Spawns output ports for a sequencer track following the $N+1$ grow-on-demand rule.
///
/// Connected ports are spawned first in stable alphabetical order, followed by the
/// spare `midi_out_*` port and finally spare `cv*_out_*` ports so existing connected
/// cables never shift vertically when spare or expanded ports appear below them.
fn port_lane_order(name: &str) -> (bool, bool, bool, Option<usize>, &str) {
    let is_cv = name.starts_with(CV_PORT_PREFIX);
    let is_generic_midi_out = name.starts_with(MIDI_OUT_PORT_PREFIX);
    let row = extract_compact_track_row_from_pin(name);
    (is_cv, is_generic_midi_out, row.is_none(), row, name)
}

fn spawn_sequencer_output_ports(
    parent: &mut bevy::ecs::hierarchy::ChildSpawnerCommands,
    target_count: usize,
    info: &NodeConnectionInfo,
) {
    use crate::modules::core::OutputPort;

    let mut ports = compute_sequencer_output_ports(target_count, info);
    ports.sort_by(|(name_a, _), (name_b, _)| {
        let conn_a = info.connected_pins.contains(name_a);
        let conn_b = info.connected_pins.contains(name_b);
        conn_b
            .cmp(&conn_a)
            .then_with(|| port_lane_order(name_a).cmp(&port_lane_order(name_b)))
    });

    for (name, data_type) in ports {
        parent.spawn(OutputPort { name, data_type });
    }
}

/// Finds the output container entity and root entity for a sequencer node by traversing the hierarchy.
fn find_output_container(
    queries: &DynamicPortQueries,
    content_parent: &ChildOf,
) -> Option<(Entity, Entity, NodeId)> {
    let body_entity = match queries.parent.get(content_parent.0) {
        Ok(p) => p.0,
        Err(e) => {
            debug!(
                "Parent query failed for content_parent {:?}: {e}",
                content_parent.0
            );
            return None;
        }
    };
    let root_entity = match queries.parent.get(body_entity) {
        Ok(p) => p.0,
        Err(e) => {
            debug!("Parent query failed for body_entity {body_entity:?}: {e}");
            return None;
        }
    };
    let node_id = match queries.node_id.get(root_entity) {
        Ok(id) => *id,
        Err(e) => {
            debug!("NodeId query failed for root_entity {root_entity:?}: {e}");
            return None;
        }
    };

    let children = match queries.children.get(body_entity) {
        Ok(c) => c,
        Err(e) => {
            debug!("Children query failed for body_entity {body_entity:?}: {e}");
            return None;
        }
    };
    let container = children
        .iter()
        .find(|&child| queries.output_container.contains(child))?;

    Some((container, root_entity, node_id))
}

fn update_sequencer_definition_outputs(
    q_node_definition: &mut Query<&mut crate::audio::graph::NodeDefinitionComponent>,
    root_entity: Entity,
    target_count: usize,
    info: &NodeConnectionInfo,
) {
    use audio_engine::graph::{DataType, PortDefinition, PortType};

    use crate::modules::core::PortDataType;

    let Ok(mut def) = q_node_definition.get_mut(root_entity) else {
        return;
    };
    let ports = compute_sequencer_output_ports(target_count, info);
    for (name, dt) in ports {
        if !def.outputs.iter().any(|p| p.name == name) {
            let dtype = match dt {
                PortDataType::Audio => DataType::Audio,
                PortDataType::Midi => DataType::Midi,
                PortDataType::Control => DataType::Control,
            };
            def.outputs.push(PortDefinition::new(
                name.clone(),
                vec![dtype],
                PortType::Optional,
                format!("Sequencer output {name}"),
            ));
        }
    }
}

pub fn manage_dynamic_ports(
    mut commands: Commands,
    audio_graph: Res<AudioGraph>,
    (interaction_state, mut drag_cache): (
        Option<Res<crate::ui::interaction::InteractionState>>,
        Local<crate::modules::core::DragAnchorCache>,
    ),
    mut q_sequencer: Query<(Entity, &ChildOf, &mut UniversalSequencerPortState)>,
    mut queries: DynamicPortQueries,
    backend: Res<AudioBackend>,
    mut state: ResMut<crate::core::state::TonaRackState>,
) {
    let interaction_changed = interaction_state
        .as_ref()
        .is_some_and(bevy::prelude::DetectChanges::is_changed);
    let drag_anchors_changed =
        interaction_changed && drag_cache.sync_and_changed(interaction_state.as_deref());
    if !audio_graph.is_changed() && !drag_anchors_changed {
        return;
    }

    let (active_drag, detached_anchor) =
        crate::modules::core::DragAnchorCache::extract_anchors(interaction_state.as_deref());
    let connection_info = build_connection_info(&audio_graph, active_drag, detached_anchor);

    for (_, content_parent, mut port_state) in &mut q_sequencer {
        let Some((container_entity, root_entity, node_id)) =
            find_output_container(&queries, content_parent)
        else {
            continue;
        };
        if !state.as_ref().nodes.contains_key(&node_id.0) {
            continue;
        }

        let default_info = NodeConnectionInfo::default();
        let info = connection_info.get(&node_id).unwrap_or(&default_info);
        let target_count = (info.max_out_idx + SPARE_PORT_COUNT_OFFSET) as usize;

        let needs_rebuild = target_count != port_state.output_count
            || port_state.cv1_connected != info.cv1_connected
            || port_state.cv2_active != info.cv2_active_set
            || port_state.connected_pins != info.connected_pins;

        if target_count != port_state.output_count {
            port_state.output_count = target_count;
            info!(
                "[UniversalSequencer] Dynamic Port Update for {:?} -> {} ports",
                node_id, target_count
            );

            if let Some(node_data) = state.nodes.get_mut(&node_id.0)
                && let Some(sequencer_state) = node_data
                    .state
                    .as_any_mut()
                    .downcast_mut::<SequencerState>()
                && target_count > sequencer_state.sequencer_data.tracks.len()
            {
                sequencer_state.resize_tracks(target_count);
            }
        }

        if needs_rebuild {
            port_state.cv1_connected.clone_from(&info.cv1_connected);
            port_state.cv2_active.clone_from(&info.cv2_active_set);
            port_state.connected_pins.clone_from(&info.connected_pins);

            if let Ok(ports) = queries.children.get(container_entity) {
                for port in ports {
                    commands.entity(*port).try_despawn();
                }
            }
            commands.entity(container_entity).with_children(|p| {
                spawn_sequencer_output_ports(p, target_count, info);
            });
            update_sequencer_definition_outputs(
                &mut queries.node_definition,
                root_entity,
                target_count,
                info,
            );

            if let Err(e) = backend.command_sender.try_send(AudioCommand::ForceRebuild) {
                error!("Failed to send force rebuild: {:?}", e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::core::PortDataType;

    #[test]
    fn test_n_plus_1_unconnected_sequencer_spawns_only_spare_ports() {
        let info = NodeConnectionInfo::default();
        let ports = compute_sequencer_output_ports(1, &info);
        let names: Vec<&str> = ports.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["cv1_out_0", "midi_out_0"]);
    }

    #[test]
    fn test_n_plus_1_eurorack_vibes_legacy_aliases_spawns_5_ports_not_9() {
        let mut info = NodeConnectionInfo {
            max_out_idx: 1,
            ..Default::default()
        };
        info.connected_pins.insert("midi_drums_0".to_string());
        info.connected_pins.insert("midi_synth_0".to_string());
        info.connected_pins.insert("midi_synth_1".to_string());

        let ports = compute_sequencer_output_ports(3, &info);
        let names: Vec<&str> = ports.iter().map(|(n, _)| n.as_str()).collect();
        // N = 3 connected (midi_drums_0, midi_synth_0, midi_synth_1)
        // + 1 spare MIDI (midi_out_2) + 1 spare CV (cv1_out_0) = 5 ports (instead of 9)
        assert_eq!(
            names,
            vec![
                "cv1_out_0",
                "midi_drums_0",
                "midi_out_2",
                "midi_synth_0",
                "midi_synth_1"
            ]
        );
        for (name, dt) in &ports {
            if name.starts_with("midi") {
                assert_eq!(*dt, PortDataType::Midi);
            } else {
                assert_eq!(*dt, PortDataType::Control);
            }
        }
    }

    #[test]
    fn test_n_plus_1_cv1_connected_exposes_cv2_and_next_cv1() {
        let mut info = NodeConnectionInfo {
            max_out_idx: 0,
            ..Default::default()
        };
        info.connected_pins.insert("midi_out_0".to_string());
        info.connected_pins.insert("cv1_out_0".to_string());
        info.cv1_connected.insert(0);

        let ports = compute_sequencer_output_ports(2, &info);
        let names: Vec<&str> = ports.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "cv1_out_0",
                "cv1_out_1",
                "cv2_out_0",
                "midi_out_0",
                "midi_out_1"
            ]
        );
    }

    #[test]
    fn test_compact_visible_track_rows_grows_and_shrinks_1_to_8() {
        use crate::audio::graph::Wire;

        let seq_id = NodeId(uuid::Uuid::from_u128(700));
        let dest_id = NodeId(uuid::Uuid::from_u128(701));
        let mut graph = AudioGraph::default();

        // Empty sequencer shows 1 starter row aligned with `midi_out_0`.
        assert_eq!(compute_compact_visible_track_rows(&graph, seq_id), 1);

        // Plugging 3 legacy pins (`midi_drums_0`, `midi_synth_0`, `midi_synth_1`) -> 3 rows 1:1.
        for pin in ["midi_drums_0", "midi_synth_0", "midi_synth_1"] {
            graph.wires.push(Wire {
                source_node: seq_id,
                source_pin: pin.to_string(),
                target_node: dest_id,
                target_pin: "midi".to_string(),
            });
        }
        assert_eq!(compute_compact_visible_track_rows(&graph, seq_id), 3);

        // Adding `midi_synth_2` -> 4 rows, and adding spare `midi_out_3` -> grows to 5 rows!
        graph.wires.push(Wire {
            source_node: seq_id,
            source_pin: "midi_synth_2".to_string(),
            target_node: dest_id,
            target_pin: "midi".to_string(),
        });
        assert_eq!(compute_compact_visible_track_rows(&graph, seq_id), 4);

        graph.wires.push(Wire {
            source_node: seq_id,
            source_pin: "midi_out_3".to_string(),
            target_node: dest_id,
            target_pin: "midi".to_string(),
        });
        assert_eq!(compute_compact_visible_track_rows(&graph, seq_id), 5);

        // Unplugging `midi_out_3` and `midi_synth_2` shrinks live 5 -> 4 -> 3!
        graph.wires.pop();
        assert_eq!(compute_compact_visible_track_rows(&graph, seq_id), 4);
        graph.wires.pop();
        assert_eq!(compute_compact_visible_track_rows(&graph, seq_id), 3);

        graph.wires.push(Wire {
            source_node: seq_id,
            source_pin: "midi_out_6".to_string(),
            target_node: dest_id,
            target_pin: "midi".to_string(),
        });
        assert_eq!(compute_compact_visible_track_rows(&graph, seq_id), 7);

        graph.wires.push(Wire {
            source_node: seq_id,
            source_pin: "midi_out_11".to_string(),
            target_node: dest_id,
            target_pin: "midi".to_string(),
        });
        assert_eq!(compute_compact_visible_track_rows(&graph, seq_id), 8);
    }
}
