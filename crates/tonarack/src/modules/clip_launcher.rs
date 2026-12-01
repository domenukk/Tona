//! Clip Launcher module.

pub use audio_engine::modules::clip_launcher::{ClipLauncherNode, ClipLauncherState};
use bevy::prelude::*;

use crate::{audio::graph::GraphNode, core::module::TonaRackModule};

/// The `ClipLauncher` module provides a grid-based clip launcher with follow actions.
#[derive(Debug, Default)]
pub struct ClipLauncherModule;

const ICON_SVG_PATH: &str = "M3.5 4 H9.5 V9.5 H3.5 Z M14.5 4 H20.5 V9.5 H14.5 Z M3.5 14.5 H9.5 V20 H3.5 Z M14.5 14.5 L20.5 17.25 L14.5 20 Z";

impl TonaRackModule for ClipLauncherModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        "Grid-based clip launcher with follow actions."
    }

    fn name(&self) -> &'static str {
        "Clip Launcher"
    }

    fn category(&self) -> &'static str {
        "Sequencer"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(ClipLauncherNode::default())
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(ClipLauncherState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<ClipLauncherState>(
            self.name(),
            raw_json,
        )
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(launcher_node) = node.as_any_mut().downcast_mut::<ClipLauncherNode>()
            && let Some(state) = node_data.state.as_any().downcast_ref::<ClipLauncherState>()
        {
            launcher_node.state = state.clone();
            if !launcher_node.state.tracks.is_empty() {
                launcher_node.track_count = launcher_node.state.tracks.len();
            }
        }
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(commands, parent, &ClipLauncherNode::default());
    }

    fn plugin(&self, app: &mut App) {
        app.add_systems(
            Update,
            (tag_clip_launcher_ui_elements, manage_dynamic_clip_launcher)
                .chain()
                .before(crate::ui::widgets::expansion::animate_node_expansion),
        );
    }
}

/// Maximum number of track lanes supported by `ClipLauncherNode`.
pub const MAX_CLIP_LAUNCHER_LANES: usize = 16;

/// Output pin prefixes for `ClipLauncherNode` per-track CV lanes.
const CLIP_LAUNCHER_LANE_PREFIXES: &[&str] =
    &["pattern_cv_out_", "volume_cv_out_", "length_cv_out_"];

/// Extracts the 0-based track lane index from a `ClipLauncher` output pin name.
#[must_use]
pub fn extract_clip_launcher_lane(name: &str) -> Option<usize> {
    for prefix in CLIP_LAUNCHER_LANE_PREFIXES {
        if let Some(num_str) = name.strip_prefix(prefix)
            && let Ok(num) = num_str.parse::<usize>()
        {
            return (num < MAX_CLIP_LAUNCHER_LANES).then_some(num);
        }
    }
    None
}

#[derive(Component, Debug)]
pub struct ClipLauncherLaneInfo {
    pub lane: usize,
    pub node_id: crate::audio::graph::NodeId,
}

/// Reusable scratch maps avoiding per-event heap allocations in [`manage_dynamic_clip_launcher`].
#[derive(Default, Debug)]
pub struct ClipLauncherDynamicScratch {
    clip_launcher_nodes: std::collections::HashSet<crate::audio::graph::NodeId>,
    max_lanes: std::collections::HashMap<crate::audio::graph::NodeId, usize>,
    all_target_lanes: std::collections::HashMap<crate::audio::graph::NodeId, usize>,
}

type ClipLauncherTagAddedFilter = Or<(
    Added<crate::ui::widgets::ports::Port>,
    Added<crate::core::module::ModuleTypeComponent>,
)>;

type ClipLauncherTagNodeQueries<'w, 's> = (
    Query<
        'w,
        's,
        (
            &'static crate::core::module::ModuleTypeComponent,
            &'static crate::audio::graph::NodeId,
        ),
    >,
    Query<'w, 's, (), ClipLauncherTagAddedFilter>,
);

#[derive(Default, Debug)]
pub struct ClipLauncherTagScratch {
    nodes: std::collections::HashSet<crate::audio::graph::NodeId>,
    initialized: bool,
}

pub fn tag_clip_launcher_ui_elements(
    mut commands: Commands,
    q_ports: Query<(Entity, &crate::ui::widgets::ports::Port), Without<ClipLauncherLaneInfo>>,
    (q_nodes, q_added): ClipLauncherTagNodeQueries,
    mut scratch: Local<ClipLauncherTagScratch>,
) {
    if scratch.initialized && q_added.is_empty() {
        return;
    }
    scratch.initialized = true;

    scratch.nodes.clear();
    for (mod_type, node_id) in q_nodes.iter() {
        if matches!(mod_type.0.as_str(), "Clip Launcher" | "ClipLauncher") {
            scratch.nodes.insert(*node_id);
        }
    }
    if scratch.nodes.is_empty() {
        return;
    }

    for (entity, port) in q_ports.iter() {
        if scratch.nodes.contains(&port.node_id)
            && let Some(lane) = extract_clip_launcher_lane(&port.pin_id)
        {
            commands.entity(entity).insert(ClipLauncherLaneInfo {
                lane,
                node_id: port.node_id,
            });
        }
    }
}

pub fn manage_dynamic_clip_launcher(
    audio_graph: Res<crate::audio::graph::AudioGraph>,
    interaction_state: Option<Res<crate::ui::interaction::InteractionState>>,
    q_nodes: Query<(
        &crate::core::module::ModuleTypeComponent,
        &crate::audio::graph::NodeId,
    )>,
    mut q_elements: Query<(&mut Node, &ClipLauncherLaneInfo)>,
    q_new_elements: Query<Entity, Added<ClipLauncherLaneInfo>>,
    (mut drag_cache, mut scratch): (
        Local<crate::modules::core::DragAnchorCache>,
        Local<ClipLauncherDynamicScratch>,
    ),
) {
    let interaction_changed = interaction_state
        .as_ref()
        .is_some_and(bevy::prelude::DetectChanges::is_changed);
    let drag_anchors_changed =
        interaction_changed && drag_cache.sync_and_changed(interaction_state.as_deref());
    if !audio_graph.is_changed() && q_new_elements.is_empty() && !drag_anchors_changed {
        return;
    }

    let ClipLauncherDynamicScratch {
        clip_launcher_nodes,
        max_lanes,
        all_target_lanes,
    } = &mut *scratch;

    clip_launcher_nodes.clear();
    for (mod_type, node_id) in q_nodes.iter() {
        if matches!(mod_type.0.as_str(), "Clip Launcher" | "ClipLauncher") {
            clip_launcher_nodes.insert(*node_id);
        }
    }

    if clip_launcher_nodes.is_empty() {
        return;
    }

    let drag_anchors: [Option<(crate::audio::graph::NodeId, &str)>; 2] =
        crate::modules::core::DragAnchorCache::extract_anchors(interaction_state.as_deref()).into();

    max_lanes.clear();
    for wire in &audio_graph.wires {
        if clip_launcher_nodes.contains(&wire.source_node)
            && let Some(num) = extract_clip_launcher_lane(&wire.source_pin)
        {
            max_lanes
                .entry(wire.source_node)
                .and_modify(|m| *m = (*m).max(num))
                .or_insert(num);
        }
    }
    for (drag_node, drag_pin) in drag_anchors.into_iter().flatten() {
        if clip_launcher_nodes.contains(&drag_node)
            && let Some(num) = extract_clip_launcher_lane(drag_pin)
        {
            max_lanes
                .entry(drag_node)
                .and_modify(|m| *m = (*m).max(num))
                .or_insert(num);
        }
    }

    all_target_lanes.clear();
    for &node_id in clip_launcher_nodes.iter() {
        let max_lane_opt = max_lanes.get(&node_id).copied();
        let target_lanes = match max_lane_opt {
            Some(m) => (m + 2).min(MAX_CLIP_LAUNCHER_LANES),
            None => 1,
        };
        all_target_lanes.insert(node_id, target_lanes);
    }

    // Hide/Show UI Elements
    for (mut node, lane_info) in &mut q_elements {
        if let Some(&target_lanes) = all_target_lanes.get(&lane_info.node_id) {
            let new_display = if lane_info.lane < target_lanes {
                Display::Flex
            } else {
                Display::None
            };
            if node.display != new_display {
                node.display = new_display;
            }
        }
    }
}
