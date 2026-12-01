use bevy::prelude::*;
use vut::{Interaction, animations::AnimationTracks};

use crate::{
    audio::graph::{AudioGraph, DataType, NodeId},
    ui::{
        interaction::{InteractionMode, InteractionState},
        widgets::{
            Selected, knob::Knob, node::NodeViewport, ports::Port, radio_group::RadioGroup,
            toggle::Toggle,
        },
    },
};

/// Component on the root `NodeViewport` tracking its visual expansion state.
///
/// Every node participates in port disclosure: unconnected ports are hidden by
/// default (`Display::None`) and revealed when the node is selected/focused or
/// a wire drag is in progress.
#[derive(Component, Debug, Reflect, Clone, Copy, Default)]
#[reflect(Component)]
pub struct NodeExpansion {
    /// Current visual scale or interpolation fraction (0.0 = collapsed, 1.0 = expanded).
    pub factor: f32,
    /// Target expansion state: true = expanded (selected/focused/wire-hovered node), false = collapsed.
    pub target_expanded: bool,
    /// Whether the node is explicitly selected or focused by the user.
    pub user_selected: bool,
    /// Whether ports should be revealed for active cable wiring.
    pub show_ports_for_wiring: bool,
    /// Whether the node is currently hovered by a wire end during connection.
    pub hovered_with_wire: bool,
}

/// Component added to individual parameter item wrappers to measure and animate their layout size.
#[derive(Component, Debug, Reflect, Clone, Default)]
#[reflect(Component)]
pub struct ParameterItem {
    /// The parameter name this item controls.
    pub param_name: String,
    /// The computed/rendered layout height when fully expanded.
    pub expanded_height: f32,
}

/// Local snapshot of the narrow `InteractionState` subset that affects `NodeExpansion` targets,
/// preventing 1 px cursor motion from waking expansion updates every frame.
#[derive(Debug, Default)]
pub struct ExpansionStateSnapshot {
    initialized: bool,
    dragging_wire: bool,
    focused_node: Option<Entity>,
    wire_hovered_node: Option<NodeId>,
}

/// Local snapshot of wire-drag anchors affecting port/parameter visibility in `animate_node_expansion`.
#[derive(Debug, Default)]
pub struct ExpansionAnchorSnapshot {
    initialized: bool,
    dragging_wire: bool,
    focused_node: Option<Entity>,
    active_drag_anchor: Option<(NodeId, String)>,
    detached_port: Option<(NodeId, String)>,
}

impl ExpansionAnchorSnapshot {
    fn update_if_changed(
        &mut self,
        dragging_wire: bool,
        focused_node: Option<Entity>,
        active_drag_anchor: Option<(NodeId, &str)>,
        detached_anchor: Option<(NodeId, &str)>,
    ) -> bool {
        let same_active = match (&self.active_drag_anchor, active_drag_anchor) {
            (None, None) => true,
            (Some((sn, sp)), Some((an, ap))) => *sn == an && sp == ap,
            _ => false,
        };
        let same_detached = match (&self.detached_port, detached_anchor) {
            (None, None) => true,
            (Some((sn, sp)), Some((dn, dp))) => *sn == dn && sp == dp,
            _ => false,
        };
        if self.initialized
            && self.dragging_wire == dragging_wire
            && self.focused_node == focused_node
            && same_active
            && same_detached
        {
            return false;
        }
        self.initialized = true;
        self.dragging_wire = dragging_wire;
        self.focused_node = focused_node;
        self.active_drag_anchor = active_drag_anchor.map(|(nid, pin)| (nid, pin.to_string()));
        self.detached_port = detached_anchor.map(|(nid, pin)| (nid, pin.to_string()));
        true
    }
}

type InitNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static crate::audio::graph::NodeDefinitionComponent,
        &'static crate::core::module::ModuleTypeComponent,
    ),
    (With<crate::audio::graph::AudioNode>, Without<NodeExpansion>),
>;

/// Initializes the `NodeExpansion` component on newly spawned DSP nodes.
pub fn init_node_expansion(
    mut commands: Commands,
    q_nodes: InitNodeQuery,
    _: Option<Res<crate::core::module::ModuleRegistry>>,
) {
    for (entity, _, _) in &q_nodes {
        commands.entity(entity).insert(NodeExpansion::default());
    }
}

type MeasureParameterItemQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut ParameterItem, &'static ComputedNode),
    (
        Without<NodeViewport>,
        Or<(Added<ParameterItem>, Changed<ComputedNode>)>,
    ),
>;

/// Measures and records the fully expanded heights of newly spawned `ParameterItem` controls.
pub fn measure_parameter_items(mut q_items: MeasureParameterItemQuery) {
    for (mut item, computed) in &mut q_items {
        if item.expanded_height == 0.0 {
            let h = computed.size().y * computed.inverse_scale_factor;
            if h > 0.0 {
                item.expanded_height = h;
            }
        }
    }
}

type ExpansionStateDirtyFilter = Or<(Added<Selected>, Changed<Interaction>)>;

/// Updates the target expansion state based on selection/focus and cable drag,
/// skipping idle frames when relevant interaction fields and node selection have not changed.
pub fn update_node_expansion_state(
    mut q_nodes: Query<(
        Entity,
        &NodeId,
        &Interaction,
        Has<Selected>,
        &mut NodeExpansion,
    )>,
    q_dirty: Query<(), ExpansionStateDirtyFilter>,
    mut removed_selected: RemovedComponents<Selected>,
    interaction_state: Res<InteractionState>,
    mut last_snap: Local<ExpansionStateSnapshot>,
) {
    let had_removed_selection = removed_selected.read().count() > 0;
    let dragging_wire = matches!(
        interaction_state.mode,
        InteractionMode::DraggingWire { .. } | InteractionMode::WiringPending { .. }
    );
    let focused_node = interaction_state.focused_node;
    let wire_hovered_node = if dragging_wire {
        interaction_state.hovered_port.as_ref().map(|(nid, _)| *nid)
    } else {
        None
    };

    let interaction_changed = !last_snap.initialized
        || last_snap.dragging_wire != dragging_wire
        || last_snap.focused_node != focused_node
        || last_snap.wire_hovered_node != wire_hovered_node;
    let global_clean = !interaction_changed && !had_removed_selection && q_dirty.is_empty();

    last_snap.initialized = true;
    last_snap.dragging_wire = dragging_wire;
    last_snap.focused_node = focused_node;
    last_snap.wire_hovered_node = wire_hovered_node;

    let selected_count = q_nodes
        .iter()
        .filter(|(ent, _, _, is_sel, _)| *is_sel || focused_node == Some(*ent))
        .count();
    let single_node_focus = selected_count <= 1;

    for (entity, node_id, interaction, is_selected, mut expansion) in &mut q_nodes {
        if global_clean && !expansion.is_added() {
            continue;
        }
        let is_wire_hovered = dragging_wire
            && (*interaction == Interaction::Hovered || wire_hovered_node == Some(*node_id));

        let is_focused = focused_node == Some(entity);
        let user_selected = (is_selected || is_focused) && single_node_focus;
        let target_expanded = user_selected || is_wire_hovered;

        if expansion.hovered_with_wire != is_wire_hovered
            || expansion.show_ports_for_wiring != dragging_wire
            || expansion.user_selected != user_selected
            || expansion.target_expanded != target_expanded
        {
            expansion.hovered_with_wire = is_wire_hovered;
            expansion.show_ports_for_wiring = dragging_wire;
            expansion.user_selected = user_selected;
            expansion.target_expanded = target_expanded;
        }
    }
}

type PortAnimQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Port,
        Option<&'static Node>,
        Option<&'static AnimationTracks>,
        Has<crate::ui::widgets::ports::RequiredPort>,
    ),
    Without<ParameterItem>,
>;

type ItemAnimQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static ParameterItem,
        Option<&'static Node>,
        Option<&'static AnimationTracks>,
    ),
    Without<Port>,
>;

type NodeAnimQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static NodeId,
        &'static NodeExpansion,
        Option<&'static crate::core::module::ModuleTypeComponent>,
        Option<&'static crate::audio::graph::NodeDefinitionComponent>,
    ),
>;

type ContainerNodeQuery<'w, 's> =
    Query<'w, 's, &'static Node, (Without<Port>, Without<ParameterItem>)>;

mod flexible_lanes;
pub mod overview;

use flexible_lanes::{
    FlexibleLaneContext, MIN_EXPANDED_DRUM_PAD_LANES, build_flexible_lane_context,
    extract_drum_pad_param, is_core_drum_pad_param, is_core_poly_synth_param,
    should_show_flexible_port,
};
use overview::{
    MAX_OVERVIEW_KNOB_SLOTS, ParameterDisplayItem, is_always_visible_panel,
    is_collapsed_only_panel, is_parameter_modified, select_collapsed_overview_params,
};

/// Port margin when visible.
const PORT_EXPANDED_MARGIN: f32 = 2.0;
/// Maximum left/right port column width difference unified so center controls sit dead-center.
const PORT_SYMMETRY_SNAP_THRESHOLD_PX: f32 = 68.0;

type ExpansionChangedFilter = Or<(
    Changed<NodeExpansion>,
    Added<Port>,
    Changed<Port>,
    Added<ParameterItem>,
    Changed<Knob>,
    Changed<Toggle>,
    Changed<RadioGroup>,
)>;

type ExpansionStateContext<'w, 's> = (
    Res<'w, AudioGraph>,
    Option<Res<'w, InteractionState>>,
    Query<'w, 's, (), ExpansionChangedFilter>,
    Local<'s, ExpansionAnchorSnapshot>,
);

type HierarchyAndContainerQueries<'w, 's> = (
    Query<'w, 's, &'static Children>,
    Query<'w, 's, &'static ChildOf>,
    ContainerNodeQuery<'w, 's>,
    Query<'w, 's, (), With<crate::ui::auto_builder::NodeParameterContainer>>,
);

/// Toggles `Display` on ports and parameter controls, running only when topology,
/// expansion state, relevant drag anchors, or parameter widgets change.
pub fn animate_node_expansion(
    mut commands: Commands,
    q_nodes: NodeAnimQuery,
    q_ports: PortAnimQuery,
    q_items: ItemAnimQuery,
    q_widgets: (Query<&Knob>, Query<&Toggle>, Query<&RadioGroup>),
    (children_query, parent_query, q_containers, q_param_containers): HierarchyAndContainerQueries,
    (graph, interaction_state, q_dirty, mut last_anchors): ExpansionStateContext,
) {
    let dragging_wire = interaction_state.as_ref().is_some_and(|is| {
        matches!(
            is.mode,
            InteractionMode::DraggingWire { .. } | InteractionMode::WiringPending { .. }
        )
    });
    let focused_node = interaction_state.as_ref().and_then(|is| is.focused_node);
    let active_drag_anchor = interaction_state.as_ref().and_then(|is| match &is.mode {
        InteractionMode::DraggingWire {
            source_node,
            source_pin,
            ..
        }
        | InteractionMode::WiringPending {
            source_node,
            source_pin,
            ..
        } => Some((*source_node, source_pin.as_str())),
        _ => None,
    });
    let detached_anchor = interaction_state
        .as_ref()
        .and_then(|is| is.detached_port.as_ref())
        .map(|(nid, pin)| (*nid, pin.as_str()));

    let anchors_changed = last_anchors.update_if_changed(
        dragging_wire,
        focused_node,
        active_drag_anchor,
        detached_anchor,
    );
    if !graph.is_changed() && !anchors_changed && q_dirty.is_empty() {
        return;
    }

    let mut found_ports = Vec::new();
    let mut found_items = Vec::new();
    for (node_entity, node_id, expansion, module_type_opt, node_def_opt) in &q_nodes {
        found_ports.clear();
        found_items.clear();
        let mut has_auto_param_container = false;
        collect_ui_children(
            node_entity,
            &children_query,
            (&q_ports, &q_items, &q_param_containers),
            &mut found_ports,
            &mut found_items,
            &mut has_auto_param_container,
        );

        let module_name = module_type_opt.map_or("", |m| m.0.as_str());
        let definition = node_def_opt.map(std::ops::Deref::deref);
        let lane_ctx = build_flexible_lane_context(
            *node_id,
            module_name,
            &graph,
            active_drag_anchor,
            detached_anchor,
        );

        toggle_port_display(
            &mut commands,
            &found_ports,
            *expansion,
            (&graph, active_drag_anchor, detached_anchor),
            &lane_ctx,
            (&parent_query, &q_containers),
        );
        toggle_parameter_display(
            &mut commands,
            &found_items,
            *expansion,
            (definition, has_auto_param_container),
            (&children_query, &parent_query, &q_containers),
            &q_widgets,
            &lane_ctx,
        );
    }
}

/// Maximum number of visible ports in a single column before enabling multi-column wrap.
const PORT_WRAP_THRESHOLD: usize = 16;

type DragPortAnchor<'a> = Option<(NodeId, &'a str)>;
type PortGraphContext<'a> = (&'a AudioGraph, DragPortAnchor<'a>, DragPortAnchor<'a>);
type PortDisplayItem<'a> = (
    Entity,
    &'a Port,
    Option<&'a Node>,
    Option<&'a AnimationTracks>,
    bool,
);

/// Sets `Display::None` or `Display::Flex` on port wrappers.
fn toggle_port_display(
    commands: &mut Commands,
    ports: &[PortDisplayItem<'_>],
    expansion: NodeExpansion,
    (graph, active_drag_anchor, detached_anchor): PortGraphContext<'_>,
    lane_ctx: &FlexibleLaneContext,
    (parent_query, q_containers): (&Query<&ChildOf>, &ContainerNodeQuery),
) {
    let is_port_connected = |p: &Port| -> bool {
        active_drag_anchor.is_some_and(|(dn, dp)| dn == p.node_id && dp == p.pin_id)
            || detached_anchor.is_some_and(|(dn, dp)| dn == p.node_id && dp == p.pin_id)
            || graph.wires.iter().any(|w| {
                (w.source_node == p.node_id && w.source_pin == p.pin_id)
                    || (w.target_node == p.node_id && w.target_pin == p.pin_id)
            })
    };

    let first_signal_input_pin = ports
        .iter()
        .find(|(_, p, _, _, is_req)| {
            p.is_input && (*is_req || matches!(p.data_type, DataType::Audio | DataType::Midi))
        })
        .or_else(|| ports.iter().find(|(_, p, _, _, _)| p.is_input))
        .map(|(_, p, _, _, _)| p.pin_id.as_str());

    let is_signal_input = |p: &Port| -> bool {
        p.is_input && matches!(p.data_type, DataType::Audio | DataType::Midi)
    };
    let is_indexed_signal_input = |p: &Port| -> bool {
        is_signal_input(p)
            && (p.pin_id.chars().last().is_some_and(|c| c.is_ascii_digit())
                || p.pin_id == "aux_in"
                || p.pin_id == "in_b")
    };
    let last_connected_input_idx = ports
        .iter()
        .enumerate()
        .rfind(|(_, (_, p, _, _, _))| p.is_input && is_port_connected(p))
        .map(|(idx, _)| idx);
    let spare_input_pin = ports
        .iter()
        .enumerate()
        .find(|(idx, (_, p, _, _, _))| {
            !is_port_connected(p)
                && match last_connected_input_idx {
                    Some(last) => *idx > last && is_indexed_signal_input(p),
                    None => is_signal_input(p),
                }
        })
        .map(|(_, (_, p, _, _, _))| p.pin_id.as_str());

    let last_connected_output_idx = ports
        .iter()
        .enumerate()
        .rfind(|(_, (_, p, _, _, _))| !p.is_input && is_port_connected(p))
        .map(|(idx, _)| idx);
    let spare_output_pin = ports
        .iter()
        .enumerate()
        .find(|(idx, (_, p, _, _, _))| {
            !p.is_input
                && !is_port_connected(p)
                && last_connected_output_idx.is_none_or(|last| *idx > last)
        })
        .map(|(_, (_, p, _, _, _))| p.pin_id.as_str());

    let mut visible_inputs = 0usize;
    let mut visible_outputs = 0usize;
    let mut max_visible_in_chars = 0usize;
    let mut max_visible_out_chars = 0usize;
    let mut input_container = None;
    let mut output_container = None;
    let full_port_expand =
        expansion.user_selected || (expansion.target_expanded && !expansion.hovered_with_wire);

    for &(port_entity, port, node_opt, _, is_required) in ports {
        if port.is_input && input_container.is_none() {
            input_container = parent_query.get(port_entity).map_or(None, |p| Some(p.0));
        } else if !port.is_input && output_container.is_none() {
            output_container = parent_query.get(port_entity).map_or(None, |p| Some(p.0));
        }

        let is_connected = is_port_connected(port);
        let should_show = should_show_flexible_port(
            port,
            is_connected,
            full_port_expand,
            first_signal_input_pin,
            spare_input_pin,
            spare_output_pin,
            lane_ctx,
        ) || (is_required
            && !matches!(
                lane_ctx.module_name.as_str(),
                "Mixer"
                    | "AudioModMatrix"
                    | "Voice Combiner"
                    | "Clip Launcher"
                    | "ClipLauncher"
                    | "Universal Sequencer"
                    | "Drum Machine"
                    | "Tona"
            ));

        if should_show {
            if port.is_input {
                visible_inputs += 1;
                max_visible_in_chars = max_visible_in_chars.max(port.pin_id.len());
            } else {
                visible_outputs += 1;
                max_visible_out_chars = max_visible_out_chars.max(port.pin_id.len());
            }
        }

        let current_display = node_opt.map_or(Display::Flex, |n| n.display);
        let target_display = if should_show {
            Display::Flex
        } else {
            Display::None
        };

        if current_display != target_display {
            let target_margin = if should_show {
                PORT_EXPANDED_MARGIN
            } else {
                0.0
            };
            commands
                .entity(port_entity)
                .entry::<Node>()
                .and_modify(move |mut node| {
                    node.display = target_display;
                    node.margin = UiRect::all(Val::Px(target_margin));
                });
        }
    }

    sync_port_container_layout(
        commands,
        q_containers,
        (input_container, output_container),
        (visible_inputs, visible_outputs),
        (max_visible_in_chars, max_visible_out_chars),
    );
}

fn compute_visible_port_col_width(visible_count: usize, max_chars: usize) -> f32 {
    use crate::ui::widgets::ports::{
        INPUT_PORT_EMPTY_MIN_WIDTH_PX, PORT_CHAR_WIDTH_ESTIMATE_PX, PORT_MIN_COLUMN_WIDTH_PX,
        PORT_ROW_CHROME_WIDTH_PX,
    };
    if visible_count == 0 {
        INPUT_PORT_EMPTY_MIN_WIDTH_PX
    } else {
        (max_chars as f32 * PORT_CHAR_WIDTH_ESTIMATE_PX + PORT_ROW_CHROME_WIDTH_PX)
            .max(PORT_MIN_COLUMN_WIDTH_PX)
    }
}

fn sync_port_container_layout(
    commands: &mut Commands,
    q_containers: &ContainerNodeQuery,
    (input_container, output_container): (Option<Entity>, Option<Entity>),
    (visible_inputs, visible_outputs): (usize, usize),
    (max_in_chars, max_out_chars): (usize, usize),
) {
    let raw_in_w = compute_visible_port_col_width(visible_inputs, max_in_chars);
    let raw_out_w = compute_visible_port_col_width(visible_outputs, max_out_chars);
    let both_single_col = visible_inputs > 0
        && visible_outputs > 0
        && visible_inputs <= PORT_WRAP_THRESHOLD
        && visible_outputs <= PORT_WRAP_THRESHOLD;
    let (in_min_w, out_min_w) =
        if both_single_col && (raw_in_w - raw_out_w).abs() <= PORT_SYMMETRY_SNAP_THRESHOLD_PX {
            let sym = raw_in_w.max(raw_out_w);
            (sym, sym)
        } else {
            (raw_in_w, raw_out_w)
        };

    if let Some(in_cont) = input_container {
        let target_display = if visible_inputs == 0 {
            Display::None
        } else {
            Display::Flex
        };
        let target_wrap = if visible_inputs > PORT_WRAP_THRESHOLD {
            FlexWrap::Wrap
        } else {
            FlexWrap::NoWrap
        };
        let target_min_width = Val::Px(in_min_w);
        if q_containers.get(in_cont).is_ok_and(|n| {
            n.flex_wrap != target_wrap
                || n.display != target_display
                || n.min_width != target_min_width
        }) {
            commands
                .entity(in_cont)
                .entry::<Node>()
                .and_modify(move |mut node| {
                    node.display = target_display;
                    node.flex_wrap = target_wrap;
                    node.min_width = target_min_width;
                });
        }
    }
    if let Some(out_cont) = output_container {
        let target_display = if visible_outputs == 0 {
            Display::None
        } else {
            Display::Flex
        };
        let target_wrap = if visible_outputs > PORT_WRAP_THRESHOLD {
            FlexWrap::Wrap
        } else {
            FlexWrap::NoWrap
        };
        let target_min_width = Val::Px(out_min_w);
        if q_containers.get(out_cont).is_ok_and(|n| {
            n.flex_wrap != target_wrap
                || n.display != target_display
                || n.min_width != target_min_width
        }) {
            commands
                .entity(out_cont)
                .entry::<Node>()
                .and_modify(move |mut node| {
                    node.display = target_display;
                    node.flex_wrap = target_wrap;
                    node.min_width = target_min_width;
                });
        }
    }
}

/// Sets `Display::None` or `Display::Flex` on parameter items and sizes parent knob rows to visible columns.
fn toggle_parameter_display(
    commands: &mut Commands,
    items: &[ParameterDisplayItem<'_>],
    expansion: NodeExpansion,
    (definition, has_auto_param_container): (Option<&audio_engine::graph::NodeDefinition>, bool),
    (children_query, parent_query, q_containers): (
        &Query<&Children>,
        &Query<&ChildOf>,
        &ContainerNodeQuery,
    ),
    q_widgets: &(Query<&Knob>, Query<&Toggle>, Query<&RadioGroup>),
    lane_ctx: &FlexibleLaneContext,
) {
    let (q_knobs, q_toggles, q_radios) = q_widgets;
    let expand_params =
        expansion.user_selected || (expansion.target_expanded && !expansion.hovered_with_wire);
    let is_mixer = lane_ctx.module_name == "Mixer";
    let is_drum_machine = lane_ctx.module_name == "Drum Machine";
    let is_poly_synth = lane_ctx.module_name == "Poly Synth";

    let (collapsed_visible, collapsed_count) = if expand_params {
        ([usize::MAX; MAX_OVERVIEW_KNOB_SLOTS], 0)
    } else {
        select_collapsed_overview_params(
            items,
            definition,
            &lane_ctx.module_name,
            has_auto_param_container,
            &lane_ctx.connected_mixer_lanes,
            children_query,
            q_widgets,
        )
    };

    let mut knob_grid_counts: Vec<(Entity, usize)> = Vec::new();

    for (idx, &(item_entity, item, node_opt, _)) in items.iter().enumerate() {
        let should_show = if is_always_visible_panel(&item.param_name) {
            true
        } else if is_mixer {
            if expand_params {
                if item.param_name == "master_gain" {
                    true
                } else {
                    let is_changed = is_parameter_modified(
                        item_entity,
                        children_query,
                        q_knobs,
                        q_toggles,
                        q_radios,
                    );
                    let is_active_lane = crate::modules::mixer::extract_lane_number(
                        &item.param_name,
                    )
                    .is_some_and(|lane| {
                        if lane_ctx.connected_mixer_lanes.is_empty() {
                            lane == 0
                        } else {
                            lane_ctx.connected_mixer_lanes.contains(&lane)
                        }
                    });
                    is_active_lane
                        && (is_changed
                            || crate::modules::mixer::is_core_mixer_param(&item.param_name))
                }
            } else {
                collapsed_visible[..collapsed_count].contains(&idx)
            }
        } else if is_drum_machine && expand_params {
            let is_changed =
                is_parameter_modified(item_entity, children_query, q_knobs, q_toggles, q_radios);
            if let Some((pad_idx, suffix)) = extract_drum_pad_param(&item.param_name) {
                let max_pad = lane_ctx
                    .spare_drum_pad_lane
                    .map_or(MIN_EXPANDED_DRUM_PAD_LANES, |s| {
                        s.max(MIN_EXPANDED_DRUM_PAD_LANES)
                    });
                is_changed || (pad_idx <= max_pad && is_core_drum_pad_param(suffix))
            } else {
                true
            }
        } else if is_poly_synth && expand_params {
            is_core_poly_synth_param(&item.param_name)
                || is_parameter_modified(item_entity, children_query, q_knobs, q_toggles, q_radios)
        } else if is_collapsed_only_panel(&item.param_name) {
            !expand_params
        } else {
            expand_params || collapsed_visible[..collapsed_count].contains(&idx)
        };

        let is_knob_item = q_knobs.contains(item_entity)
            || children_query
                .get(item_entity)
                .is_ok_and(|ch| ch.iter().any(|c| q_knobs.contains(c)));
        if is_knob_item && let Ok(parent_of) = parent_query.get(item_entity) {
            let grid_ent = parent_of.0;
            if let Some(entry) = knob_grid_counts.iter_mut().find(|(e, _)| *e == grid_ent) {
                entry.1 += usize::from(should_show);
            } else {
                knob_grid_counts.push((grid_ent, usize::from(should_show)));
            }
        }

        let current_display = node_opt.map_or(Display::Flex, |n| n.display);
        let target_display = if should_show {
            Display::Flex
        } else {
            Display::None
        };

        if current_display != target_display {
            commands
                .entity(item_entity)
                .entry::<Node>()
                .and_modify(move |mut node| {
                    node.display = target_display;
                });
        }
    }

    sync_knob_grid_widths(commands, q_containers, &knob_grid_counts);
}

fn sync_knob_grid_widths(
    commands: &mut Commands,
    q_containers: &ContainerNodeQuery,
    knob_grid_counts: &[(Entity, usize)],
) {
    use crate::ui::auto_builder::compute_knob_grid_row_width;

    for &(grid_ent, visible_knobs) in knob_grid_counts {
        let Ok(grid_node) = q_containers.get(grid_ent) else {
            continue;
        };
        if grid_node.flex_direction != FlexDirection::Row || grid_node.flex_wrap != FlexWrap::Wrap {
            continue;
        }
        let target_display = if visible_knobs == 0 {
            Display::None
        } else {
            Display::Flex
        };
        let row_w = compute_knob_grid_row_width(visible_knobs);
        let want_min = Val::Px(row_w);
        let want_max = Val::Px(row_w);
        if grid_node.display != target_display
            || grid_node.min_width != want_min
            || grid_node.max_width != want_max
        {
            commands
                .entity(grid_ent)
                .entry::<Node>()
                .and_modify(move |mut node| {
                    node.display = target_display;
                    node.min_width = want_min;
                    node.max_width = want_max;
                });
        }
    }
}

type UiTraversalQueries<'a, 'w, 's> = (
    &'a PortAnimQuery<'w, 's>,
    &'a ItemAnimQuery<'w, 's>,
    &'a Query<'w, 's, (), With<crate::ui::auto_builder::NodeParameterContainer>>,
);

fn collect_ui_children<'a>(
    entity: Entity,
    children_query: &Query<&Children>,
    queries: UiTraversalQueries<'a, '_, '_>,
    ports: &mut Vec<PortDisplayItem<'a>>,
    items: &mut Vec<ParameterDisplayItem<'a>>,
    has_auto_param_container: &mut bool,
) {
    let (q_ports, q_items, q_param_containers) = queries;
    if q_param_containers.contains(entity) {
        *has_auto_param_container = true;
    }
    if let Ok((e, port, n, t, is_req)) = q_ports.get(entity) {
        ports.push((e, port, n, t, is_req));
    }
    if let Ok((e, item, n, t)) = q_items.get(entity) {
        items.push((e, item, n, t));
    }

    if let Ok(children) = children_query.get(entity) {
        for child in children.iter() {
            collect_ui_children(
                child,
                children_query,
                queries,
                ports,
                items,
                has_auto_param_container,
            );
        }
    }
}

/// Plugin for dynamic DSP node expansion and port/widget collapsing.
#[derive(Debug)]
pub struct NodeExpansionPlugin;

impl Plugin for NodeExpansionPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<NodeExpansion>()
            .register_type::<ParameterItem>()
            .add_systems(
                Update,
                (
                    init_node_expansion,
                    ApplyDeferred,
                    measure_parameter_items,
                    update_node_expansion_state.after(crate::ui::interaction::handle_interactions),
                    animate_node_expansion
                        .after(update_node_expansion_state)
                        .after(crate::ui::widgets::ports::hydrate_ports),
                    ApplyDeferred,
                )
                    .chain(),
            )
            .add_systems(
                PostUpdate,
                (
                    init_node_expansion,
                    ApplyDeferred,
                    update_node_expansion_state,
                    animate_node_expansion,
                    ApplyDeferred,
                )
                    .chain()
                    .after(crate::ui::widgets::ports::hydrate_ports)
                    .before(bevy::ui::UiSystems::Layout),
            );
    }
}

#[cfg(test)]
mod tests;
