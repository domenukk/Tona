//! Polyphonic subtractive synthesizer module.
//!
//! This module provides the `PolySynthModule`, which manages multiple
//! synthesis voices for simultaneous multi-note playback.

pub use audio_engine::modules::poly_synth::{
    LoadingVoice, PolySynthNode, PolySynthPatch, PolySynthState, Voice,
};
use bevy::prelude::*;
use vut::{Button, Interaction};

use crate::audio::graph::{GraphMessage, GraphNode};

const TAB_FONT_SIZE_PX: f32 = 11.0;
const TAB_PAD_X_PX: f32 = 12.0;
const TAB_PAD_Y_PX: f32 = 5.0;
const TAB_MARGIN_PX: f32 = 2.0;
const TAB_BORDER_PX: f32 = 1.0;
const TAB_RADIUS_PX: f32 = 4.0;
const TAB_ROW_MARGIN_BOTTOM_PX: f32 = 6.0;
const TAB_KNOB_CELL_WIDTH_PX: f32 = crate::ui::widgets::knob::KNOB_CELL_OUTER_WIDTH_PX + 2.0;
const TAB_MAX_WIDTH_PX: f32 = 340.0;
const TAB_ACTIVE_BG: Color = crate::ui::theme::Theme::CHASSIS_KEYCAP_ACTIVE;
const TAB_INACTIVE_BG: Color = crate::ui::theme::Theme::CHASSIS_KEYCAP;
const TAB_ACTIVE_BORDER: Color = crate::ui::theme::Theme::CHASSIS_KEYCAP_ACTIVE;
const TAB_INACTIVE_BORDER: Color = crate::ui::theme::Theme::CHASSIS_BORDER;
const TAB_ACTIVE_TEXT: Color = crate::ui::theme::Theme::TEXT_PRIMARY;
const TAB_INACTIVE_TEXT: Color = crate::ui::theme::Theme::INK_PRIMARY;
const DEFAULT_MAX_VOICES: usize = 16;

/// The `PolySynth` module provides full polyphonic synthesis.
///
/// It wraps a collection of mono synth voices and handles voice
/// allocation, allowing the user to play complex chords and overlapping
/// melodies with a single instrument.
#[derive(Debug)]
pub struct PolySynthModule {
    pub max_voices: usize,
}

impl Default for PolySynthModule {
    fn default() -> Self {
        Self {
            max_voices: DEFAULT_MAX_VOICES,
        }
    }
}

impl PolySynthModule {
    fn build_tab_buttons(commands: &mut Commands, parent: Entity) -> Entity {
        let buttons_row = commands
            .spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    width: Val::Percent(100.0),
                    column_gap: Val::Px(TAB_MARGIN_PX * 2.0),
                    margin: UiRect::bottom(Val::Px(TAB_ROW_MARGIN_BOTTOM_PX)),
                    ..default()
                },
                crate::ui::widgets::expansion::ParameterItem {
                    param_name: "poly_synth_tabs".to_string(),
                    expanded_height: 0.0,
                },
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .id();
        commands.entity(parent).add_child(buttons_row);

        commands.entity(buttons_row).with_children(|b| {
            b.spawn((
                Button,
                Node {
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    padding: UiRect::axes(Val::Px(TAB_PAD_X_PX), Val::Px(TAB_PAD_Y_PX)),
                    border: UiRect::all(Val::Px(TAB_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(TAB_RADIUS_PX)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(TAB_ACTIVE_BG),
                BorderColor::from(TAB_ACTIVE_BORDER),
                PolySynthTabButton {
                    tab: PolySynthTab::Synthesis,
                },
                bevy::ui::FocusPolicy::Block,
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .with_children(|text_parent| {
                text_parent.spawn((
                    Text::new("Synthesis"),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(TAB_FONT_SIZE_PX),
                        ..default()
                    },
                    TextColor(TAB_ACTIVE_TEXT),
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ));
            });
            b.spawn((
                Button,
                Node {
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    padding: UiRect::axes(Val::Px(TAB_PAD_X_PX), Val::Px(TAB_PAD_Y_PX)),
                    border: UiRect::all(Val::Px(TAB_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(TAB_RADIUS_PX)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(TAB_INACTIVE_BG),
                BorderColor::from(TAB_INACTIVE_BORDER),
                PolySynthTabButton {
                    tab: PolySynthTab::MPE,
                },
                bevy::ui::FocusPolicy::Block,
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .with_children(|text_parent| {
                text_parent.spawn((
                    Text::new("MPE Setup"),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(TAB_FONT_SIZE_PX),
                        ..default()
                    },
                    TextColor(TAB_INACTIVE_TEXT),
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ));
            });
        });
        buttons_row
    }

    fn build_param_tab(
        commands: &mut Commands,
        parent: Entity,
        tab: PolySynthTab,
        params: Vec<audio_engine::graph::ParameterDefinition>,
    ) {
        let mut enum_params = Vec::new();
        let mut toggle_params = Vec::new();
        let mut knob_params = Vec::new();
        for param in params {
            if param.enum_labels.is_some() {
                enum_params.push(param);
            } else if param.is_integer && (param.max - param.min).abs() < 1.1 {
                toggle_params.push(param);
            } else {
                knob_params.push(param);
            }
        }

        let cols = (knob_params.len().clamp(1, 4)) as f32;
        let grid_width = (cols * TAB_KNOB_CELL_WIDTH_PX).min(TAB_MAX_WIDTH_PX);

        let container = commands
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(6.0),
                    width: Val::Auto,
                    max_width: Val::Px(TAB_MAX_WIDTH_PX),
                    display: if tab == PolySynthTab::Synthesis {
                        Display::Flex
                    } else {
                        Display::None
                    },
                    ..default()
                },
                PolySynthTabContainer { tab },
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .id();
        commands.entity(parent).add_child(container);

        for param in enum_params {
            if let Some(labels) = param.enum_labels {
                let default_idx = param.default as usize;
                crate::ui::widgets::radio_group::spawn_radio_group(
                    commands,
                    container,
                    crate::ui::widgets::radio_group::RadioGroupParams {
                        label: &param.label,
                        param_name: &param.name,
                        options: &labels,
                        initial_index: default_idx,
                        default_index: default_idx,
                    },
                );
            }
        }

        if !knob_params.is_empty() {
            let knob_grid = commands
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: bevy::ui::FlexWrap::Wrap,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Start,
                        width: Val::Auto,
                        max_width: Val::Px(grid_width),
                        ..default()
                    },
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .id();
            commands.entity(container).add_child(knob_grid);
            for param in knob_params {
                crate::ui::widgets::controls::spawn_knob(
                    commands,
                    knob_grid,
                    &param.label,
                    &param.name,
                    (param.min, param.max),
                    (param.default, param.default),
                );
            }
        }

        if !toggle_params.is_empty() {
            let toggle_row = commands
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: bevy::ui::FlexWrap::Wrap,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Start,
                        column_gap: Val::Px(6.0),
                        width: Val::Auto,
                        max_width: Val::Px(TAB_MAX_WIDTH_PX),
                        ..default()
                    },
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .id();
            commands.entity(container).add_child(toggle_row);
            for param in toggle_params {
                crate::ui::widgets::controls::spawn_toggle(
                    commands,
                    toggle_row,
                    &param.label,
                    &param.name,
                    param.default > 0.5,
                    param.default > 0.5,
                );
            }
        }
    }
}

/// `PolySynthTab` enum.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PolySynthTab {
    #[default]
    Synthesis,
    MPE,
}

/// `PolySynthTabContainer` struct.
#[derive(Component, Debug)]
pub struct PolySynthTabContainer {
    /// The `tab`.
    pub tab: PolySynthTab,
}

/// `PolySynthTabButton` struct.
#[derive(Component, Debug)]
pub struct PolySynthTabButton {
    /// The `tab`.
    pub tab: PolySynthTab,
}

const ICON_SVG_PATH: &str = "M3 7.5 C6 4 9 4 12 7.5 C15 11 18 11 21 7.5 M3 12.5 C6 9 9 9 12 12.5 C15 16 18 16 21 12.5 M3 17.5 C6 14 9 14 12 17.5 C15 21 18 21 21 17.5";

impl crate::core::module::TonaRackModule for PolySynthModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Poly Synth"
    }

    fn category(&self) -> &'static str {
        "Instruments"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(PolySynthState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<PolySynthState>(
            self.name(),
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(PolySynthNode::new(self.max_voices))
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        for param in node.parameters() {
            if let Some(val) = node_data.state.get_parameter(&param.name) {
                node.set_parameter(&param.name, val);
            }
        }
        if let Some(poly_state) = node_data.state.as_any().downcast_ref::<PolySynthState>() {
            node.handle_message(GraphMessage::Custom(std::sync::Arc::new(
                poly_state.clone(),
            )));
        }
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        use audio_engine::graph::ParameterDefinition;

        const FILTER_LP_MODEL_IDX: usize = 6;
        const FILTER_HP_MODEL_IDX: usize = 7;

        let node = self.spawn_audio_node();

        let mut params = node.parameters();
        if params.is_empty() {
            return;
        }

        for param in &mut params {
            if param.name == "filter_type"
                && let Some(ref mut labels) = param.enum_labels
            {
                if let Some(slot) = labels.get_mut(FILTER_LP_MODEL_IDX) {
                    "ms_lp".clone_into(slot);
                }
                if let Some(slot) = labels.get_mut(FILTER_HP_MODEL_IDX) {
                    "ms_hp".clone_into(slot);
                }
            }
        }

        // Append extended PolySynthState controls so the modular synth UI exposes
        // all filter topologies, filter envelope, curve tension, velocity matrix,
        // unison/glide, and MPE cutoff modulation parameters.
        let filter_type_labels =
            "svf_lp svf_hp svf_bp svf_notch ladder_2p ladder_4p ms_lp ms_hp diode_lp"
                .split_whitespace()
                .map(String::from)
                .collect();
        let extra_params = [
            ParameterDefinition::new_enum("filter_type", "Filter Type", filter_type_labels, 0),
            ParameterDefinition::new("filter_env_amount", "Filter Env Amount", -96.0, 96.0, 0.0)
                .with_unit("st"),
            ParameterDefinition::new("filter_attack", "Filter Attack", 0.0001, 10.0, 0.01)
                .with_unit("s"),
            ParameterDefinition::new("filter_decay", "Filter Decay", 0.001, 10.0, 0.1)
                .with_unit("s"),
            ParameterDefinition::new("filter_sustain", "Filter Sustain", 0.0, 1.0, 0.8),
            ParameterDefinition::new("filter_release", "Filter Release", 0.001, 10.0, 0.2)
                .with_unit("s"),
            ParameterDefinition::new("filter_keytrack", "Filter Keytrack", 0.0, 1.0, 0.5),
            ParameterDefinition::new("keyboard_pan", "Keyboard Pan", 0.0, 1.0, 1.0),
            ParameterDefinition::new("attack_curve", "Attack Curve", -1.0, 1.0, 0.0),
            ParameterDefinition::new("decay_curve", "Decay Curve", -1.0, 1.0, -0.5),
            ParameterDefinition::new("release_curve", "Release Curve", -1.0, 1.0, -0.5),
            ParameterDefinition::new("vel_to_amp", "Vel to Amp", 0.0, 1.0, 0.7),
            ParameterDefinition::new("vel_to_cutoff", "Vel to Cutoff", -60.0, 60.0, 0.0)
                .with_unit("st"),
            ParameterDefinition::new("vel_to_filter_env", "Vel to Filter Env", -1.0, 1.0, 0.0),
            ParameterDefinition::new("vel_to_attack", "Vel to Attack", -1.0, 1.0, 0.0),
            ParameterDefinition::new("vel_curve", "Velocity Curve", -1.0, 1.0, 0.0),
            ParameterDefinition::new_int("legato", "Legato", 0.0, 1.0, 0.0),
            ParameterDefinition::new("unison", "Unison", 0.0, 1.0, 0.0),
            ParameterDefinition::new("osc_mix", "Osc Mix", 0.0, 1.0, 0.0),
            ParameterDefinition::new("glide", "Glide", 0.0, 1.0, 0.0),
            ParameterDefinition::new(
                "mpe_p_cutoff",
                "Pressure -> Cutoff",
                -96.0,
                96.0,
                audio_engine::modules::poly_synth::state::DEFAULT_MPE_PRESSURE_TO_CUTOFF_ST,
            )
            .with_unit("st"),
            ParameterDefinition::new("mpe_t_cutoff", "Timbre -> Cutoff", -96.0, 96.0, 0.0)
                .with_unit("st"),
        ];
        for ep in extra_params {
            if !params.iter().any(|p| p.name == ep.name) {
                params.push(ep);
            }
        }

        let mut synthesis_params = Vec::new();
        let mut mpe_params = Vec::new();
        for p in params {
            if p.name.starts_with("mpe_") {
                mpe_params.push(p);
            } else {
                synthesis_params.push(p);
            }
        }

        crate::ui::widgets::blocks_lens::spawn_blocks_lens_and_actions(
            commands,
            parent,
            "Poly Synth",
        );
        let pad_spacer = commands
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    margin: UiRect::bottom(Val::Px(8.0)),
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
        commands.entity(parent).add_child(pad_spacer);
        crate::ui::widgets::synth_pad::spawn_synth_performance_pad(commands, pad_spacer);
        Self::build_tab_buttons(commands, parent);
        Self::build_param_tab(commands, parent, PolySynthTab::Synthesis, synthesis_params);
        Self::build_param_tab(commands, parent, PolySynthTab::MPE, mpe_params);
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(PolySynthNode::NODE_DOC, self.name())
    }
}

/// Local cache of previously synced `PolySynthState` instances per node UUID.
#[derive(Default, Debug)]
pub struct PolySynthStateCache(std::collections::HashMap<uuid::Uuid, PolySynthState>);

/// Synchronizes the global state to the audio thread.
pub fn sync_poly_synth_state(
    state: Res<crate::core::state::TonaRackState>,
    backend: Res<crate::audio::backend::AudioBackend>,
    sync_state: Res<crate::audio::backend::SyncState>,
    mut cache: Local<PolySynthStateCache>,
    mut retry_pending: Local<bool>,
) {
    // Skip during preset loading: the audio engine hasn't received SpawnNode
    // commands yet, so SendNodeMessage would fail with "NodeId not found".
    if sync_state.loading_preset
        || (!state.is_changed() && !sync_state.is_changed() && !*retry_pending)
    {
        return;
    }

    cache.0.retain(|uuid, _| state.nodes.contains_key(uuid));
    let mut any_failed = false;

    for (uuid, node_data) in &state.nodes {
        let graph_node_id = crate::audio::graph::NodeId(*uuid);
        if !sync_state.spawned_nodes.contains(&graph_node_id) {
            continue;
        }
        if let Some(s) = node_data.state.as_any().downcast_ref::<PolySynthState>() {
            // Deduplicate: Only send if state changed from last known
            if let Some(cached) = cache.0.get(uuid)
                && cached == s
            {
                continue;
            }

            let node_id = audio_engine::NodeId(*uuid);
            match backend.command_sender.try_send(
                crate::audio::backend::AudioCommand::SendNodeMessage(
                    node_id,
                    GraphMessage::Custom(std::sync::Arc::new(s.clone())),
                ),
            ) {
                Ok(()) => {
                    cache.0.insert(*uuid, s.clone());
                }
                Err(e) => {
                    any_failed = true;
                    error!("Failed to send poly synth state to audio thread: {:?}", e);
                }
            }
        }
    }

    *retry_pending = any_failed;
}

/// System to handle tab button clicks.
pub fn poly_synth_tab_system(
    mut interaction_query: Query<
        (Entity, &Interaction, &PolySynthTabButton, &ChildOf),
        Changed<Interaction>,
    >,
    parent_query: Query<&ChildOf>,
    mut container_query: Query<(&PolySynthTabContainer, &ChildOf, &mut Node)>,
    mut button_style_query: Query<(
        &PolySynthTabButton,
        &ChildOf,
        &mut BackgroundColor,
        Option<&mut BorderColor>,
        &Children,
    )>,
    mut text_color_query: Query<&mut TextColor>,
) {
    for (_, interaction, tab_button, parent) in &mut interaction_query {
        if *interaction == crate::Interaction::Pressed {
            // button parent is buttons_row. buttons_row parent is the module root entity.
            if let Ok(buttons_row_parent) = parent_query.get(parent.parent()) {
                let module_root = buttons_row_parent.parent();

                // Update containers
                for (container, container_parent, mut node) in &mut container_query {
                    if container_parent.parent() == module_root {
                        if container.tab == tab_button.tab {
                            node.display = Display::Flex;
                        } else {
                            node.display = Display::None;
                        }
                    }
                }

                // Update button styles
                for (other_button, other_parent, mut bg, border_opt, children) in
                    &mut button_style_query
                {
                    if other_parent.parent() == parent.parent() {
                        let is_active = other_button.tab == tab_button.tab;
                        bg.0 = if is_active {
                            TAB_ACTIVE_BG
                        } else {
                            TAB_INACTIVE_BG
                        };
                        if let Some(mut border) = border_opt {
                            *border = BorderColor::from(if is_active {
                                TAB_ACTIVE_BORDER
                            } else {
                                TAB_INACTIVE_BORDER
                            });
                        }
                        if let Some(child) = children.first()
                            && let Ok(mut text_color) = text_color_query.get_mut(*child)
                        {
                            text_color.0 = if is_active {
                                TAB_ACTIVE_TEXT
                            } else {
                                TAB_INACTIVE_TEXT
                            };
                        }
                    }
                }
            }
        }
    }
}

/// `PolySynthPlugin` struct.
#[derive(Debug)]
pub struct PolySynthPlugin;

impl Plugin for PolySynthPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            (sync_poly_synth_state.after(crate::audio::backend::sync_audio_graph),),
        );
        app.add_systems(Update, poly_synth_tab_system);
    }
}
