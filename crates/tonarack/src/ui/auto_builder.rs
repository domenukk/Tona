use audio_engine::graph::{DataType, GraphNode};
use bevy::prelude::*;

use crate::{
    modules::core::{InputPort, OutputPort, PortDataType},
    ui::widgets::{
        controls::{spawn_knob, spawn_toggle},
        radio_group::{RadioGroupParams, spawn_radio_group},
    },
};

/// Marker component for the flex-wrap container holding a node's parameter widgets (`Knob`, `Toggle`, `RadioGroup`).
#[derive(Component, Debug, Default)]
pub struct NodeParameterContainer;

/// Marker component for the multi-column rotary knob row/grid inside [`NodeParameterContainer`].
#[derive(Component, Debug, Default)]
pub struct NodeKnobGrid;

/// Maximum number of knob columns per horizontal grid row.
pub const MAX_KNOB_GRID_COLUMNS: f32 = 4.0;
/// Horizontal gap between knob columns inside `knob_grid`.
pub const KNOB_GRID_COLUMN_GAP_PX: f32 = 6.0;
/// Vertical gap between wrapped knob rows inside `knob_grid`.
pub const KNOB_GRID_ROW_GAP_PX: f32 = 7.0;
/// Vertical gap between parameter widget tiers (Enums -> Knobs -> Toggles).
pub const PARAMETER_CONTAINER_ROW_GAP_PX: f32 = 7.0;
/// Horizontal gap between compact toggle switches.
const TOGGLE_ROW_COLUMN_GAP_PX: f32 = 6.0;
/// Vertical gap between wrapped compact toggle rows.
const TOGGLE_ROW_GAP_PX: f32 = 4.0;
/// Extra slack pixels ensuring floating-point rounding never prematurely wraps a knob column.
pub const PARAMETER_ROW_WIDTH_SLACK_PX: f32 = 8.0;
/// Maximum horizontal width of a parameter grid row.
pub const MAX_PARAMETER_ROW_WIDTH_PX: f32 = MAX_KNOB_GRID_COLUMNS
    * crate::ui::widgets::knob::KNOB_CELL_OUTER_WIDTH_PX
    + (MAX_KNOB_GRID_COLUMNS - 1.0) * KNOB_GRID_COLUMN_GAP_PX
    + PARAMETER_ROW_WIDTH_SLACK_PX;

/// Computes the horizontal pixel width of a rotary knob grid row for `visible_knobs` active knobs.
#[must_use]
pub const fn compute_knob_grid_row_width(visible_knobs: usize) -> f32 {
    let clamped = if visible_knobs < 1 {
        1
    } else if visible_knobs > MAX_KNOB_GRID_COLUMNS as usize {
        MAX_KNOB_GRID_COLUMNS as usize
    } else {
        visible_knobs
    };
    let cols = clamped as f32;
    let raw = cols * crate::ui::widgets::knob::KNOB_CELL_OUTER_WIDTH_PX
        + (cols - 1.0) * KNOB_GRID_COLUMN_GAP_PX
        + PARAMETER_ROW_WIDTH_SLACK_PX;
    if raw < MAX_PARAMETER_ROW_WIDTH_PX {
        raw
    } else {
        MAX_PARAMETER_ROW_WIDTH_PX
    }
}

/// Automatically builds the UI for a module based on its audio engine definition.
/// Spawns input ports, parameter widgets (knobs/switches), and output ports.
pub fn build_automatic_ui(commands: &mut Commands, parent: Entity, node: &dyn GraphNode) {
    // 1. Spawn TEMBRO "Blocks" archetype lens strip + [B]/[Seed]/[Snap] micro-actions
    let def_name = node.definition().name;
    crate::ui::widgets::blocks_lens::spawn_blocks_lens_and_actions(commands, parent, &def_name);
    if matches!(def_name.as_str(), "Synth" | "PolySynth" | "Poly Synth") {
        crate::ui::widgets::synth_pad::spawn_synth_performance_pad(commands, parent);
    } else if crate::ui::widgets::tona_reel::is_tape_reel_module_name(&def_name) {
        crate::ui::widgets::tona_reel::spawn_tona_rack_deck_strip(commands, parent);
    }

    // 2. Spawn Parameters grouped cleanly by widget tier (Enums -> Rotary Knobs -> Toggles)
    let params = node.parameters();
    if !params.is_empty() {
        let is_toggle_param = |p: &audio_engine::graph::ParameterDefinition| -> bool {
            p.enum_labels.is_none() && p.is_integer && (p.max - p.min).abs() < 1.1
        };
        let is_knob_param = |p: &audio_engine::graph::ParameterDefinition| -> bool {
            p.enum_labels.is_none() && !is_toggle_param(p)
        };

        let knob_count = params.iter().filter(|p| is_knob_param(p)).count();
        let target_width = compute_knob_grid_row_width(knob_count);

        let container = commands
            .spawn((
                NodeParameterContainer,
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(PARAMETER_CONTAINER_ROW_GAP_PX),
                    width: Val::Auto,
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .id();
        commands.entity(parent).add_child(container);

        // Tier 1: Enum / RadioGroup selectors
        for param in params.iter().filter(|p| p.enum_labels.is_some()) {
            spawn_parameter_widget(commands, container, param);
        }
        // Tier 2: Uniform Rotary Knobs in a dedicated multi-column grid container
        if knob_count > 0 {
            let knob_grid = commands
                .spawn((
                    NodeKnobGrid,
                    Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: bevy::ui::FlexWrap::Wrap,
                        align_items: AlignItems::FlexStart,
                        justify_content: JustifyContent::Center,
                        column_gap: Val::Px(KNOB_GRID_COLUMN_GAP_PX),
                        row_gap: Val::Px(KNOB_GRID_ROW_GAP_PX),
                        width: Val::Auto,
                        min_width: Val::Px(target_width),
                        max_width: Val::Px(target_width),
                        ..default()
                    },
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .id();
            commands.entity(container).add_child(knob_grid);
            for param in params.iter().filter(|p| is_knob_param(p)) {
                spawn_parameter_widget(commands, knob_grid, param);
            }
        }
        // Tier 3: Compact Toggle Switches in their own horizontal row below the knobs
        let has_toggles = params.iter().any(&is_toggle_param);
        if has_toggles {
            let toggle_row = commands
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: bevy::ui::FlexWrap::Wrap,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        column_gap: Val::Px(TOGGLE_ROW_COLUMN_GAP_PX),
                        row_gap: Val::Px(TOGGLE_ROW_GAP_PX),
                        width: Val::Auto,
                        max_width: Val::Px(target_width),
                        ..default()
                    },
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .id();
            commands.entity(container).add_child(toggle_row);
            for param in params.iter().filter(|p| is_toggle_param(p)) {
                spawn_parameter_widget(commands, toggle_row, param);
            }
        }
    }
}

/// Spawns a single parameter control widget (`RadioGroup`, `Toggle`, or `Knob`) into `container`.
pub fn spawn_parameter_widget(
    commands: &mut Commands,
    container: Entity,
    param: &audio_engine::graph::ParameterDefinition,
) {
    if let Some(labels) = &param.enum_labels {
        let default_idx = param.default as usize;
        spawn_radio_group(
            commands,
            container,
            RadioGroupParams {
                label: &param.label,
                param_name: &param.name,
                options: labels,
                initial_index: default_idx,
                default_index: default_idx,
            },
        );
    } else if param.is_integer && (param.max - param.min).abs() < 1.1 {
        // Boolean toggle (0 or 1)
        spawn_toggle(
            commands,
            container,
            &param.label,
            &param.name,
            param.default > 0.5,
            param.default > 0.5,
        );
    } else {
        let knob_ent = spawn_knob(
            commands,
            container,
            &param.label,
            &param.name,
            (param.min, param.max),
            (param.default, param.default),
        );
        let is_discrete = param.is_integer
            || param.step.is_some_and(|s| s >= 0.5)
            || param
                .flags
                .contains(audio_engine::graph::ParamFlags::STEPPED)
            || param
                .flags
                .contains(audio_engine::graph::ParamFlags::IS_ENUM);
        if is_discrete {
            commands
                .entity(knob_ent)
                .insert(crate::ui::widgets::DiscreteControl);
        }
    }
}

/// Helper to spawn only ports (inputs/outputs) for modules with custom UI.
pub fn build_automatic_ui_ports_only(
    commands: &mut Commands,
    parent: Entity,
    node: &dyn GraphNode,
) {
    let definition = node.definition();

    // Spawn Inputs
    if !definition.inputs.is_empty() {
        commands.entity(parent).with_children(|container| {
            for input in &definition.inputs {
                let dtype = map_data_type(&input.data_types);
                container.spawn((
                    InputPort {
                        name: input.name.clone(),
                        data_type: dtype,
                    },
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ));
            }
        });
    }

    // Spawn Outputs
    if !definition.outputs.is_empty() {
        commands.entity(parent).with_children(|container| {
            for output in &definition.outputs {
                let dtype = map_data_type(&output.data_types);
                container.spawn((
                    OutputPort {
                        name: output.name.clone(),
                        data_type: dtype,
                    },
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ));
            }
        });
    }
}

fn map_data_type(types: &[DataType]) -> PortDataType {
    if types.contains(&DataType::Audio) {
        PortDataType::Audio
    } else if types.contains(&DataType::Midi) {
        PortDataType::Midi
    } else {
        PortDataType::Control
    }
}
