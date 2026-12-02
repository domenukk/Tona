//! Zero-overlap preset graph layout solver and viewport auto-framing systems.

use std::collections::HashMap;

use bevy::prelude::*;
use uuid::Uuid;

use crate::core::state::TonaRackState;

/// Logical padding kept around the full graph bounds when framing the viewport.
const VIEWPORT_PADDING_PX: f32 = 60.0;
/// Minimum automatic overview zoom factor.
const MIN_FRAMING_ZOOM: f32 = 0.30;
/// Maximum automatic overview zoom factor.
const MAX_FRAMING_ZOOM: f32 = 1.0;
/// Minimum allowed UI zoom factor for inverse HUD scaling.
const MIN_HUD_UI_SCALE: f32 = 0.20;
/// Maximum allowed UI zoom factor for inverse HUD scaling.
const MAX_HUD_UI_SCALE: f32 = 5.0;
/// Width of the left sidebar file browser panel (starts collapsed/hidden by default).
const SIDEBAR_WIDTH_PX: f32 = 0.0;
/// Height of the top menu bar.
const TOP_BAR_HEIGHT_PX: f32 = 48.0;
/// Height of the bottom transport bar (arrangement panel is hidden by default).
const BOTTOM_PANEL_HEIGHT_PX: f32 = 50.0;

/// Minimum horizontal gap enforced between neighboring preset cards.
const OVERLAP_GAP_X_PX: f32 = 26.0;
/// Minimum vertical gap enforced between stacked preset cards.
const OVERLAP_GAP_Y_PX: f32 = 24.0;
/// Horizontal delta separating distinct columns from stacked same-column nodes.
const SAME_COL_THRESHOLD_PX: f32 = 90.0;
/// Horizontal tolerance used to move an entire column cohesively when shifting right.
const COL_SHIFT_COHESION_PX: f32 = 20.0;
/// Vertical proximity below which two overlapping same-column nodes separate horizontally first.
const SAME_ROW_STAGGER_Y_PX: f32 = 48.0;
/// Minimum horizontal offset required to treat two nearly co-row nodes as side-by-side.
const MIN_SIDE_BY_SIDE_DX_PX: f32 = 20.0;
/// Extra horizontal padding when detecting vertically stacked card overlap.
const VERT_STACK_X_GUARD_PX: f32 = 6.0;
/// Maximum iterative horizontal + vertical convergence passes.
const MAX_OVERLAP_CONVERGENCE_PASSES: usize = 8;
/// Minimum node count eligible for 2-row Eurorack ribbon reflow.
const RIBBON_REFLOW_MIN_NODES: usize = 6;
/// Minimum horizontal span (px) before a single-row ribbon wraps into 2 rows.
const RIBBON_REFLOW_MIN_SPAN_X_PX: f32 = 1900.0;
/// Aspect ratio (`span_x / span_y_floor`) above which a wide horizontal chain wraps to 2 rows.
const RIBBON_REFLOW_MIN_ASPECT: f32 = 4.2;
/// Minimum vertical span denominator (px) used when evaluating ribbon aspect ratio.
const RIBBON_SPAN_Y_FLOOR_PX: f32 = 220.0;
/// Vertical gap (px) inserted between Row 1 and Row 2 when wrapping a wide ribbon preset.
const RIBBON_ROW_GAP_Y_PX: f32 = 54.0;
/// Coordinate span threshold (px) below which all preset nodes are treated as unpositioned `(0, 0)` stacks.
const UNPOSITIONED_STACK_EPS_PX: f32 = 50.0;
/// Aspect ratio (`span_y / span_x`) above which a tall vertical column reflows into a balanced matrix.
const TOWER_ASPECT_THRESHOLD: f32 = 2.0;
/// Minimum grid column count when reflowing unpositioned or vertical-tower presets.
const MIN_GRID_COLS: f32 = 2.0;
/// Horizontal cell pitch (px) for matrix-reflowed presets.
const GRID_REFLOW_COL_STEP_X_PX: f32 = 410.0;
/// Vertical cell pitch (px) for matrix-reflowed presets.
const GRID_REFLOW_ROW_STEP_Y_PX: f32 = 245.0;
/// Extra column spacing (px) when spreading post-separation parallel synth towers into a matrix.
const POST_TOWER_EXTRA_COL_GAP_PX: f32 = 55.0;
/// Extra row spacing (px) when spreading post-separation parallel synth towers into a matrix.
const POST_TOWER_EXTRA_ROW_GAP_PX: f32 = 65.0;
/// Height added per dynamic flexible port lane.
const FLEX_PORT_ROW_HEIGHT_PX: f32 = 27.0;
/// Baseline sequencer output count already covered by compact card height.
const SEQ_BASELINE_OUTPUTS: usize = 2;
/// Minimum rendered lane count for multi-lane routing nodes (`Mixer`, `Voice Combiner`, `Mult`).
const MIN_FLEX_LANES: usize = 2;

// Real rendered Bevy UI logical card footprints `(width, height)` including borders and margins.
const DIMS_SYNTH: (f32, f32) = (422.0, 282.0);
const SEQ_WIDTH_PX: f32 = 492.0;
const SEQ_BASE_HEIGHT_PX: f32 = 232.0;
const SEQ_MIN_HEIGHT_PX: f32 = 242.0;
const DIMS_DRUM_MACHINE: (f32, f32) = (440.0, 266.0);
const DIMS_SAMPLER: (f32, f32) = (422.0, 246.0);
const DIMS_TONA: (f32, f32) = (396.0, 240.0);
const DIMS_CLIP_LAUNCHER: (f32, f32) = (416.0, 526.0);
const DIMS_OSC: (f32, f32) = (362.0, 270.0);
const DIMS_LFO: (f32, f32) = (312.0, 260.0);
const DIMS_VISUALIZER: (f32, f32) = (390.0, 226.0);
const DIMS_FOUR_KNOB_MODULE: (f32, f32) = (398.0, 184.0);
const DIMS_WAVETABLE: (f32, f32) = (362.0, 190.0);
const DIMS_MASTER_BUS: (f32, f32) = (362.0, 226.0);
const MIXER_BASE_WIDTH_PX: f32 = 156.0;
const MIXER_KNOB_STEP_WIDTH_PX: f32 = 62.0;
const MIXER_MIN_WIDTH_PX: f32 = 290.0;
const MIXER_BASE_HEIGHT_PX: f32 = 160.0;
const MIXER_MIN_HEIGHT_PX: f32 = 200.0;
const MIXER_KNOB_ROW_HEIGHT_PX: f32 = 64.0;
const MIXER_MAX_COLLAPSED_KNOBS: usize = 8;
const MIXER_KNOB_GRID_COLS: usize = 4;
const VOICE_COMBINER_WIDTH_PX: f32 = 314.0;
const VOICE_COMBINER_BASE_HEIGHT_PX: f32 = 170.0;
const VOICE_COMBINER_MIN_HEIGHT_PX: f32 = 204.0;
const MULT_WIDTH_PX: f32 = 264.0;
const MULT_BASE_HEIGHT_PX: f32 = 160.0;
const MULT_MIN_HEIGHT_PX: f32 = 194.0;
const DIMS_WIDE_PORT_FX: (f32, f32) = (440.0, 188.0);
const DIMS_STANDARD_FX: (f32, f32) = (352.0, 188.0);
const DIMS_IN_SIGNAL_TWO_KNOB: (f32, f32) = (356.0, 180.0);
const DIMS_TWO_KNOB_MODULE: (f32, f32) = (286.0, 180.0);
const DIMS_DEFAULT_MODULE: (f32, f32) = (342.0, 190.0);

/// Minimum valid unscaled card dimension (px) confirming Taffy UI layout has measured a node.
const MIN_MEASURED_NODE_DIM_PX: f32 = 10.0;
/// Maximum velocity squared (`px^2/s^2`) considered settled for post-layout viewport reframing.
const SETTLED_REFRAME_VEL_SQ: f32 = 0.01;
/// Maximum anchor displacement squared (`px^2`) considered settled for post-layout viewport reframing.
const SETTLED_REFRAME_DISP_SQ: f32 = 1.0;

/// Half-pixel threshold used to detect meaningful window resize deltas.
const WINDOW_RESIZE_EPS_PX: f32 = 0.5;
/// Squared-distance threshold for viewport change detection.
const VIEWPORT_DELTA_SQ_EPS: f32 = 1.0;

/// Returns estimated `(width, height)` in unscaled logical pixels for `module_name` given its
/// connected input and output cable counts, matching rendered Bevy UI node bounds.
#[must_use]
pub fn estimated_node_dimensions_for_state(
    module_name: &str,
    connected_in: usize,
    connected_out: usize,
) -> (f32, f32) {
    match module_name {
        "Poly Synth" | "Synth" | "PolySynthState" | "SynthState" => DIMS_SYNTH,
        "Universal Sequencer" | "SequencerState" => {
            let extra_out = connected_out.saturating_sub(SEQ_BASELINE_OUTPUTS) as f32;
            (
                SEQ_WIDTH_PX,
                (SEQ_BASE_HEIGHT_PX + extra_out * FLEX_PORT_ROW_HEIGHT_PX).max(SEQ_MIN_HEIGHT_PX),
            )
        }
        "Drum Machine" | "DrumMachineState" => DIMS_DRUM_MACHINE,
        "Sampler" | "SamplerModuleState" | "Granular Sampler" | "GranularModuleState" => {
            DIMS_SAMPLER
        }
        "Tona" | "Tonalang" | "TonalangState" => DIMS_TONA,
        "ClipLauncher" | "Clip Launcher" | "ClipLauncherState" => DIMS_CLIP_LAUNCHER,
        "Oscillator" | "OscillatorState" => DIMS_OSC,
        "LFO" | "Lfo" | "LfoState" => DIMS_LFO,
        "Visualizer" | "VisualizerState" => DIMS_VISUALIZER,
        "Envelope" | "EnvelopeState" | "DAHDSR" | "DahdsrState" | "Eq" | "EqState"
        | "DynamicEq" | "DynamicEqState" | "DjEq" | "DjEqState" => DIMS_FOUR_KNOB_MODULE,
        "Wavetable" | "WavetableState" => DIMS_WAVETABLE,
        "MasterBus" | "MasterBusState" => DIMS_MASTER_BUS,
        "Mixer" | "MixerState" => {
            let lanes = connected_in.saturating_add(1).max(MIN_FLEX_LANES) as f32;
            let total_knobs = if connected_in == 0 {
                MIXER_KNOB_GRID_COLS
            } else {
                connected_in
                    .saturating_add(1)
                    .clamp(2, MIXER_MAX_COLLAPSED_KNOBS)
            };
            let cols = total_knobs.min(MIXER_KNOB_GRID_COLS) as f32;
            let knob_rows = total_knobs.div_ceil(MIXER_KNOB_GRID_COLS) as f32;
            let w = (MIXER_BASE_WIDTH_PX + cols * MIXER_KNOB_STEP_WIDTH_PX).max(MIXER_MIN_WIDTH_PX);
            let port_h =
                (MIXER_BASE_HEIGHT_PX + lanes * FLEX_PORT_ROW_HEIGHT_PX).max(MIXER_MIN_HEIGHT_PX);
            let knob_h = MIXER_BASE_HEIGHT_PX + knob_rows * MIXER_KNOB_ROW_HEIGHT_PX;
            (w, port_h.max(knob_h))
        }
        "Voice Combiner" | "VoiceCombinerState" => {
            let lanes = connected_in.saturating_add(1).max(MIN_FLEX_LANES) as f32;
            (
                VOICE_COMBINER_WIDTH_PX,
                (VOICE_COMBINER_BASE_HEIGHT_PX + lanes * FLEX_PORT_ROW_HEIGHT_PX)
                    .max(VOICE_COMBINER_MIN_HEIGHT_PX),
            )
        }
        "Mult" | "MultState" => {
            let lanes = connected_out.saturating_add(1).max(MIN_FLEX_LANES) as f32;
            (
                MULT_WIDTH_PX,
                (MULT_BASE_HEIGHT_PX + lanes * FLEX_PORT_ROW_HEIGHT_PX).max(MULT_MIN_HEIGHT_PX),
            )
        }
        "Compressor" | "CompressorState" => DIMS_WIDE_PORT_FX,
        "EffectsProcessor" | "Effects Processor" | "Reverb" | "Delay" | "Chorus"
        | "ChorusState" | "Distortion" | "Ladder Filter" | "Filter" | "Filter Selection"
        | "PitchShifter" | "Pitch Shifter" | "Noise Gate" | "ModEffect" | "Mod Effect" => {
            DIMS_STANDARD_FX
        }
        "Amplifier" | "AmplifierState" => DIMS_IN_SIGNAL_TWO_KNOB,
        "Output" | "Limiter" | "Auto-Pan" | "AutoPan" | "Audio Input" | "NoteToFrequency"
        | "Note to Freq" => DIMS_TWO_KNOB_MODULE,
        _ => DIMS_DEFAULT_MODULE,
    }
}

/// Returns default estimated `(width, height)` in unscaled logical pixels for `module_name`.
#[must_use]
pub fn estimated_node_dimensions(module_name: &str) -> (f32, f32) {
    estimated_node_dimensions_for_state(module_name, 1, 1)
}

/// Counts connected `(inputs, outputs)` per node UUID in `state`.
fn compute_node_dimensions_map(state: &TonaRackState) -> HashMap<Uuid, (f32, f32)> {
    let mut port_counts: HashMap<Uuid, (usize, usize)> = HashMap::with_capacity(state.nodes.len());
    for wire in &state.wires {
        port_counts.entry(wire.dest_node).or_insert((0, 0)).0 += 1;
        port_counts.entry(wire.source_node).or_insert((0, 0)).1 += 1;
    }
    state
        .nodes
        .iter()
        .map(|(&id, node_data)| {
            let (cin, cout) = port_counts.get(&id).copied().unwrap_or((0, 0));
            let dims =
                estimated_node_dimensions_for_state(node_data.state.module_name(), cin, cout);
            (id, dims)
        })
        .collect()
}

/// Wraps ultra-wide single-row horizontal ribbon presets (`aspect > 4.2`, `nodes >= 6`)
/// into a clean 2-row 16:9 Eurorack rack while preserving left-to-right signal order.
fn reflow_wide_ribbon_graph(state: &mut TonaRackState, dims: &HashMap<Uuid, (f32, f32)>) {
    if state.nodes.len() < RIBBON_REFLOW_MIN_NODES {
        return;
    }
    let mut min_x = f32::MAX;
    let mut max_x = f32::MIN;
    let mut min_y = f32::MAX;
    let mut max_y = f32::MIN;
    for node in state.nodes.values() {
        min_x = min_x.min(node.position.x);
        max_x = max_x.max(node.position.x);
        min_y = min_y.min(node.position.y);
        max_y = max_y.max(node.position.y);
    }
    let span_x = max_x - min_x;
    let raw_span_y = max_y - min_y;
    let span_y = raw_span_y.max(RIBBON_SPAN_Y_FLOOR_PX);
    let is_unpositioned_stack =
        span_x < UNPOSITIONED_STACK_EPS_PX && raw_span_y < UNPOSITIONED_STACK_EPS_PX;
    let is_tall_tower = span_y >= RIBBON_REFLOW_MIN_SPAN_X_PX
        && (span_y / span_x.max(RIBBON_SPAN_Y_FLOOR_PX)) >= TOWER_ASPECT_THRESHOLD;
    if is_unpositioned_stack || is_tall_tower {
        let mut ids: Vec<Uuid> = state.nodes.keys().copied().collect();
        ids.sort_by(|a, b| {
            let pa = state.nodes[a].position;
            let pb = state.nodes[b].position;
            pa.x.total_cmp(&pb.x)
                .then_with(|| pa.y.total_cmp(&pb.y))
                .then_with(|| a.cmp(b))
        });
        let cols = (ids.len() as f32).sqrt().ceil().max(MIN_GRID_COLS) as usize;
        for (idx, &id) in ids.iter().enumerate() {
            let col = idx % cols;
            let row = idx / cols;
            if let Some(node) = state.nodes.get_mut(&id) {
                node.position.x = min_x + (col as f32) * GRID_REFLOW_COL_STEP_X_PX;
                node.position.y = min_y + (row as f32) * GRID_REFLOW_ROW_STEP_Y_PX;
            }
        }
        return;
    }
    if span_x < RIBBON_REFLOW_MIN_SPAN_X_PX || (span_x / span_y) < RIBBON_REFLOW_MIN_ASPECT {
        return;
    }

    let mut ids: Vec<Uuid> = state.nodes.keys().copied().collect();
    ids.sort_by(|a, b| {
        let pa = state.nodes[a].position;
        let pb = state.nodes[b].position;
        pa.x.total_cmp(&pb.x)
            .then_with(|| pa.y.total_cmp(&pb.y))
            .then_with(|| a.cmp(b))
    });

    let split_idx = ids.len().div_ceil(2);
    let row1_bottom = ids[..split_idx]
        .iter()
        .map(|id| state.nodes[id].position.y + dims[id].1)
        .fold(min_y, f32::max);
    let row2_start_x = state.nodes[&ids[split_idx]].position.x;
    let dx = row2_start_x - min_x;
    let row2_base_y = row1_bottom + RIBBON_ROW_GAP_Y_PX;

    for &id in &ids[split_idx..] {
        if let Some(node) = state.nodes.get_mut(&id) {
            node.position.x -= dx;
            node.position.y = row2_base_y + (node.position.y - min_y).max(0.0);
        }
    }
}

/// Separates any overlapping node bounding boxes in `state` across up to 8 iterative
/// horizontal + vertical convergence passes so resolving one axis never leaves residual overlap.
pub fn resolve_preset_node_overlaps(state: &mut TonaRackState) {
    if state.nodes.len() < 2 {
        return;
    }

    let dims = compute_node_dimensions_map(state);
    reflow_wide_ribbon_graph(state, &dims);
    let mut ids: Vec<Uuid> = state.nodes.keys().copied().collect();

    for _ in 0..MAX_OVERLAP_CONVERGENCE_PASSES {
        let mut moved = false;

        // Horizontal separation pass: shift overlapping right-hand columns (and co-row pairs).
        ids.sort_by(|a, b| {
            let pa = state.nodes[a].position;
            let pb = state.nodes[b].position;
            pa.x.total_cmp(&pb.x)
                .then_with(|| pa.y.total_cmp(&pb.y))
                .then_with(|| a.cmp(b))
        });
        for i in 0..ids.len() {
            for j in (i + 1)..ids.len() {
                let id_a = ids[i];
                let id_b = ids[j];
                let pos_a = state.nodes[&id_a].position;
                let pos_b = state.nodes[&id_b].position;
                let (wa, ha) = dims[&id_a];
                let (_, hb) = dims[&id_b];

                let y_overlaps = pos_a.y < pos_b.y + hb && pos_b.y < pos_a.y + ha;
                let min_b_x = pos_a.x + wa + OVERLAP_GAP_X_PX;
                if !y_overlaps || pos_b.x >= min_b_x {
                    continue;
                }

                let dx = pos_b.x - pos_a.x;
                if dx >= SAME_COL_THRESHOLD_PX {
                    let shift_x = min_b_x - pos_b.x;
                    let col_x = pos_b.x;
                    for node in state.nodes.values_mut() {
                        if node.position.x >= col_x - COL_SHIFT_COHESION_PX {
                            node.position.x += shift_x;
                        }
                    }
                    moved = true;
                } else if (pos_b.y - pos_a.y).abs() < SAME_ROW_STAGGER_Y_PX
                    && dx >= MIN_SIDE_BY_SIDE_DX_PX
                    && let Some(nb) = state.nodes.get_mut(&id_b)
                {
                    nb.position.x = min_b_x;
                    moved = true;
                }
            }
        }

        // Vertical separation pass: catches every overlapping pair including |dx| < 90px stacks.
        ids.sort_by(|a, b| {
            let pa = state.nodes[a].position;
            let pb = state.nodes[b].position;
            pa.y.total_cmp(&pb.y)
                .then_with(|| pa.x.total_cmp(&pb.x))
                .then_with(|| a.cmp(b))
        });
        for i in 0..ids.len() {
            for j in (i + 1)..ids.len() {
                let id_a = ids[i];
                let id_b = ids[j];
                let pos_a = state.nodes[&id_a].position;
                let pos_b = state.nodes[&id_b].position;
                let (wa, ha) = dims[&id_a];
                let (wb, _) = dims[&id_b];

                let x_overlaps = pos_a.x < pos_b.x + wb + VERT_STACK_X_GUARD_PX
                    && pos_b.x < pos_a.x + wa + VERT_STACK_X_GUARD_PX;
                let min_b_y = pos_a.y + ha + OVERLAP_GAP_Y_PX;
                if x_overlaps
                    && pos_b.y < min_b_y
                    && let Some(nb) = state.nodes.get_mut(&id_b)
                {
                    nb.position.y = min_b_y;
                    moved = true;
                }
            }
        }

        if !moved {
            break;
        }
    }

    if state.nodes.len() >= RIBBON_REFLOW_MIN_NODES {
        let mut min_x = f32::MAX;
        let mut max_x = f32::MIN;
        let mut min_y = f32::MAX;
        let mut max_y = f32::MIN;
        for node in state.nodes.values() {
            min_x = min_x.min(node.position.x);
            max_x = max_x.max(node.position.x);
            min_y = min_y.min(node.position.y);
            max_y = max_y.max(node.position.y);
        }
        let post_span_x = (max_x - min_x).max(RIBBON_SPAN_Y_FLOOR_PX);
        let post_span_y = max_y - min_y;
        if post_span_y >= RIBBON_REFLOW_MIN_SPAN_X_PX
            && (post_span_y / post_span_x) >= TOWER_ASPECT_THRESHOLD
        {
            ids.sort_by(|a, b| {
                let pa = state.nodes[a].position;
                let pb = state.nodes[b].position;
                pa.x.total_cmp(&pb.x)
                    .then_with(|| pa.y.total_cmp(&pb.y))
                    .then_with(|| a.cmp(b))
            });
            let cols = (ids.len() as f32).sqrt().ceil().max(MIN_GRID_COLS) as usize;
            for (idx, &id) in ids.iter().enumerate() {
                let col = idx % cols;
                let row = idx / cols;
                if let Some(node) = state.nodes.get_mut(&id) {
                    node.position.x = min_x
                        + (col as f32) * (GRID_REFLOW_COL_STEP_X_PX + POST_TOWER_EXTRA_COL_GAP_PX);
                    node.position.y = min_y
                        + (row as f32) * (GRID_REFLOW_ROW_STEP_Y_PX + POST_TOWER_EXTRA_ROW_GAP_PX);
                }
            }
        }
    }
}

/// Calculates the bounding rectangle of all nodes in `state`.
/// Returns `(min_x, max_x, min_y, max_y)` or `None` if there are no nodes.
#[must_use]
pub fn calculate_graph_bounds(state: &TonaRackState) -> Option<(f32, f32, f32, f32)> {
    if state.nodes.is_empty() {
        return None;
    }
    let dims = compute_node_dimensions_map(state);
    let mut min_x = f32::MAX;
    let mut max_x = f32::MIN;
    let mut min_y = f32::MAX;
    let mut max_y = f32::MIN;

    for (id, node_data) in &state.nodes {
        let (width, height) = dims.get(id).copied().unwrap_or(DIMS_DEFAULT_MODULE);
        min_x = min_x.min(node_data.position.x);
        max_x = max_x.max(node_data.position.x + width);
        min_y = min_y.min(node_data.position.y);
        max_y = max_y.max(node_data.position.y + height);
    }
    Some((min_x, max_x, min_y, max_y))
}

#[must_use]
fn compute_viewport_framing(bounds: (f32, f32, f32, f32), viewport_size: Vec2) -> (f32, Vec2) {
    let (min_x, max_x, min_y, max_y) = bounds;
    let width = max_x - min_x + VIEWPORT_PADDING_PX * 2.0;
    let height = max_y - min_y + VIEWPORT_PADDING_PX * 2.0;
    let scale_x = viewport_size.x / (width + SIDEBAR_WIDTH_PX);
    let scale_y = viewport_size.y / (height + TOP_BAR_HEIGHT_PX + BOTTOM_PANEL_HEIGHT_PX);
    let target_scale = scale_x
        .min(scale_y)
        .clamp(MIN_FRAMING_ZOOM, MAX_FRAMING_ZOOM);

    let center_x = f32::midpoint(min_x, max_x);
    let center_y = f32::midpoint(min_y, max_y);
    let left_margin = SIDEBAR_WIDTH_PX * target_scale;
    let top_margin = TOP_BAR_HEIGHT_PX * target_scale;
    let bottom_margin = BOTTOM_PANEL_HEIGHT_PX * target_scale;
    let win_center_x = left_margin + (viewport_size.x - left_margin) * 0.5;
    let win_center_y = top_margin + (viewport_size.y - top_margin - bottom_margin) * 0.5;
    let pan = Vec2::new(
        win_center_x / target_scale - center_x,
        win_center_y / target_scale - center_y,
    );
    (target_scale, pan)
}

/// Frames the viewport to center on the loaded graph within the visible workspace area.
pub fn frame_graph_to_viewport(
    bounds: (f32, f32, f32, f32),
    window: &bevy::window::Window,
    interaction_state: &mut Option<ResMut<crate::ui::interaction::InteractionState>>,
    world_style_query: &mut Query<&'static mut Node, With<crate::ui::editor::GraphEditorWorld>>,
) {
    let viewport_size = Vec2::new(window.width(), window.height());
    let (target_scale, pan) = compute_viewport_framing(bounds, viewport_size);
    if let Some(is) = interaction_state.as_mut() {
        is.zoom_level = target_scale;
        is.target_zoom_level = target_scale;
        is.overview_zoom = target_scale;
        is.overview_pan = pan;
        is.focused_node = None;
        is.target_world_pan = None;
        is.user_has_navigated = false;
        is.last_framed_viewport = viewport_size;
        is.pending_post_layout_reframe = true;
    }
    if let Some(mut style) = world_style_query.iter_mut().next() {
        style.left = Val::Px(pan.x);
        style.top = Val::Px(pan.y);
    }
}

/// Computes settled unscaled `(min_x, max_x, min_y, max_y)` bounds once every card has been
/// measured by Taffy (`size >= 10px`) and finished any physics overlap separation.
#[must_use]
pub(crate) fn compute_settled_real_bounds(
    cards: impl IntoIterator<Item = (Vec2, Vec2, Vec2, Vec2)>,
) -> Option<(f32, f32, f32, f32)> {
    let mut count = 0usize;
    let mut min_x = f32::MAX;
    let mut max_x = f32::MIN;
    let mut min_y = f32::MAX;
    let mut max_y = f32::MIN;
    for (current_pos, target_pos, velocity, unscaled_size) in cards {
        if !unscaled_size.is_finite()
            || unscaled_size.x < MIN_MEASURED_NODE_DIM_PX
            || unscaled_size.y < MIN_MEASURED_NODE_DIM_PX
        {
            return None;
        }
        if velocity.length_squared() > SETTLED_REFRAME_VEL_SQ
            || (target_pos - current_pos).length_squared() > SETTLED_REFRAME_DISP_SQ
        {
            return None;
        }
        count += 1;
        min_x = min_x.min(current_pos.x);
        max_x = max_x.max(current_pos.x + unscaled_size.x);
        min_y = min_y.min(current_pos.y);
        max_y = max_y.max(current_pos.y + unscaled_size.y);
    }
    (count > 0).then_some((min_x, max_x, min_y, max_y))
}

/// Reframes the viewport once after preset or patch load layout settles.
///
/// Waits for Bevy's Taffy UI layout and `apply_node_physics` to produce real `ComputedNode`
/// bounds, skipping the reframe if the user has already manually panned or zoomed.
pub fn reframe_settled_graph_to_viewport(
    mut interaction_state: Option<ResMut<crate::ui::interaction::InteractionState>>,
    window_query: Query<&bevy::window::Window, With<bevy::window::PrimaryWindow>>,
    nodes_query: Query<(&crate::ui::physics::NodePhysics, &bevy::ui::ComputedNode)>,
    mut world_style_query: Query<&mut Node, With<crate::ui::editor::GraphEditorWorld>>,
) {
    let Some(is) = interaction_state.as_mut() else {
        return;
    };
    if !is.pending_post_layout_reframe {
        return;
    }
    if is.user_has_navigated || is.focused_node.is_some() {
        is.pending_post_layout_reframe = false;
        return;
    }
    let Some(window) = window_query.iter().next() else {
        return;
    };
    let viewport_size = Vec2::new(window.width(), window.height());
    if viewport_size.x <= 0.0 || viewport_size.y <= 0.0 {
        return;
    }
    let Some(real_bounds) = compute_settled_real_bounds(nodes_query.iter().map(|(phys, comp)| {
        (
            phys.current_position,
            phys.target_position,
            phys.velocity,
            comp.size() * comp.inverse_scale_factor,
        )
    })) else {
        return;
    };
    let (target_scale, pan) = compute_viewport_framing(real_bounds, viewport_size);
    is.zoom_level = target_scale;
    is.target_zoom_level = target_scale;
    is.overview_zoom = target_scale;
    is.overview_pan = pan;
    is.last_framed_viewport = viewport_size;
    is.pending_post_layout_reframe = false;
    if let Some(mut style) = world_style_query.iter_mut().next() {
        style.left = Val::Px(pan.x);
        style.top = Val::Px(pan.y);
    }
}

type WorldAndKeyboardNodeQueries<'w, 's> = (
    Query<
        'w,
        's,
        &'static mut Node,
        (
            With<crate::ui::editor::GraphEditorWorld>,
            Without<crate::ui::widgets::keyboard::VirtualKeyboardRoot>,
        ),
    >,
    Query<
        'w,
        's,
        &'static mut Node,
        (
            With<crate::ui::widgets::keyboard::VirtualKeyboardRoot>,
            Without<crate::ui::editor::GraphEditorWorld>,
        ),
    >,
);

/// Reframes the loaded graph and re-centers `VirtualKeyboardRoot` when the window resizes,
/// unless the user has already manually panned or zoomed (`user_has_navigated == true`).
pub fn handle_window_resized_reframe(
    mut resize_events: MessageReader<bevy::window::WindowResized>,
    state: Res<TonaRackState>,
    mut interaction_state: Option<ResMut<crate::ui::interaction::InteractionState>>,
    mut window_query: Query<(Entity, &mut bevy::window::Window), With<bevy::window::PrimaryWindow>>,
    ui_scale: Option<Res<UiScale>>,
    (mut world_style_query, mut keyboard_root_query): WorldAndKeyboardNodeQueries,
) {
    let resized_dims = resize_events
        .read()
        .last()
        .map(|ev| (Some(ev.window), Vec2::new(ev.width, ev.height)));

    let target_viewport = if let Some((ev_win, dims)) = resized_dims {
        if dims.x <= 0.0 || dims.y <= 0.0 {
            return;
        }
        if let Some((win_ent, mut window)) = window_query.iter_mut().next()
            && (ev_win == Some(win_ent) || ev_win == Some(Entity::PLACEHOLDER))
            && ((window.width() - dims.x).abs() > WINDOW_RESIZE_EPS_PX
                || (window.height() - dims.y).abs() > WINDOW_RESIZE_EPS_PX)
        {
            window.resolution.set(dims.x, dims.y);
        }
        Some(dims)
    } else if let Some((_, window)) = window_query.iter().next() {
        let cur = Vec2::new(window.width(), window.height());
        let last = interaction_state
            .as_ref()
            .map_or(Vec2::ZERO, |is| is.last_framed_viewport);
        (cur.x > 0.0
            && cur.y > 0.0
            && last != Vec2::ZERO
            && (cur - last).length_squared() > VIEWPORT_DELTA_SQ_EPS)
            .then_some(cur)
    } else {
        None
    };

    let Some(viewport_size) = target_viewport else {
        return;
    };

    let user_navigated = interaction_state
        .as_ref()
        .is_some_and(|is| is.user_has_navigated);
    if !user_navigated
        && !state.nodes.is_empty()
        && let Some(bounds) = calculate_graph_bounds(&state)
    {
        let (target_scale, pan) = compute_viewport_framing(bounds, viewport_size);
        if let Some(is) = interaction_state.as_mut() {
            is.zoom_level = target_scale;
            is.target_zoom_level = target_scale;
            is.overview_zoom = target_scale;
            is.overview_pan = pan;
            is.focused_node = None;
            is.target_world_pan = None;
            is.last_framed_viewport = viewport_size;
            is.pending_post_layout_reframe = true;
        }
        if let Some(mut style) = world_style_query.iter_mut().next() {
            style.left = Val::Px(pan.x);
            style.top = Val::Px(pan.y);
        }
    } else if let Some(is) = interaction_state.as_mut() {
        is.last_framed_viewport = viewport_size;
    }

    let effective_scale = interaction_state
        .as_ref()
        .map_or_else(|| ui_scale.map_or(1.0, |s| s.0), |is| is.zoom_level);
    let inv_scale = 1.0 / effective_scale.clamp(MIN_HUD_UI_SCALE, MAX_HUD_UI_SCALE);
    let kb_width = crate::ui::widgets::keyboard::KEYBOARD_WIDTH;
    for mut kb_node in &mut keyboard_root_query {
        let next_left = Val::Px((viewport_size.x - kb_width).max(0.0) * 0.5 * inv_scale);
        let next_max_w = Val::Px(viewport_size.x * inv_scale);
        if kb_node.left != next_left || kb_node.max_width != next_max_w {
            kb_node.left = next_left;
            kb_node.max_width = next_max_w;
        }
    }
}
