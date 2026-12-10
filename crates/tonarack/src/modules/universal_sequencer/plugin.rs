use audio_engine::{data_model::SequencerState, graph::GraphNode};
use bevy::prelude::*;
use vut::{Button, Interaction};

use super::{
    BpmInteractionState, BpmValueLabel, GrooveInteractionState, SequencerAutomationLane,
    SequencerBpmArrow, SequencerBpmDisplay, SequencerClearButton, SequencerCompactOverview,
    SequencerCompactStepCell, SequencerGrid, SequencerGridSettings, SequencerGrooveKnob,
    SequencerGrooveValueLabel, SequencerLengthButton, SequencerPatternButton, SequencerPlayButton,
    SequencerRoot, SequencerUIState, SequencerViewMode, SequencerViewModeButton,
    StepInteractionState, UniversalSequencerPortState, beat_margin_for_step,
    components::{MAX_COMPACT_TRACK_ROWS, MIN_COMPACT_TRACK_ROWS, SequencerCompactTrackRow},
    handle_arpmode_interactions, handle_automation_lane_drag, handle_bpm_arrows, handle_bpm_drag,
    handle_bpm_input, handle_bpm_motion, handle_clear_interaction,
    handle_euclidean_generator_interactions, handle_groove_drag, handle_groove_motion,
    handle_mutate_generator_interactions, handle_pattern_interactions, handle_play_interaction,
    handle_playback_direction_interactions, handle_sequencer_length_interactions,
    handle_sequencer_step_interactions, handle_step_motion, handle_track_interactions,
    handle_view_mode_interactions, manage_dynamic_ports, update_automation_bar_visuals,
    update_automation_lane, update_bpm_display, update_groove_knob_visuals,
    update_length_button_visuals, update_pattern_button_visuals, update_sequencer_compact_visuals,
    update_sequencer_grid, update_step_button_visuals, update_track_button_visuals,
    update_view_mode_button_visuals,
    visuals::{
        SequencerDivisionPreset, SequencerRhythmPresetButton, compact_track_accent,
        handle_compact_sequencer_interactions, sync_sequencer_compact_track_rows,
    },
};
use crate::ui::{
    theme::Theme,
    widgets::{DetailElement, knob::Knob},
};

/// The `UniversalSequencer` module provides advanced composition tools.
///
/// It features a multi-track grid with per-step control over velocity,
/// pitch, duration, probability, and more. It can drive multiple
/// instruments simultaneously through its dynamic MIDI output ports.
#[derive(Debug, Default)]
pub struct UniversalSequencerModule;

const ICON_SVG_PATH: &str = "M3 6.5 H21 V17.5 H3 Z M7.5 6.5 V17.5 M12 6.5 V17.5 M16.5 6.5 V17.5 M3 12 H21 M5.2 9.2 h0.01 M14.2 14.8 h0.01";

impl crate::core::module::TonaRackModule for UniversalSequencerModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        include_str!("../../../../../docs/modules/universal_sequencer.md")
    }
    fn name(&self) -> &'static str {
        "Universal Sequencer"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(SequencerState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<SequencerState>(
            self.name(),
            raw_json,
        )
    }

    fn category(&self) -> &'static str {
        "Logic"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(audio_engine::modules::sequencer::SequencerNode::default())
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(seq_state) = node_data.state.as_any().downcast_ref::<SequencerState>() {
            if let Some(seq_node) = node
                .as_any_mut()
                .downcast_mut::<audio_engine::modules::sequencer::SequencerNode>()
                && seq_state.sequencer_data.tracks.is_empty()
            {
                seq_node.track_count = 0;
            }
            node.handle_message(audio_engine::graph::GraphMessage::Custom(
                std::sync::Arc::new(seq_state.clone()),
            ));
        }
    }

    fn spawn_audio_node_with_state(
        &self,
        state: Option<&crate::core::state::NodeData>,
    ) -> Box<dyn audio_engine::graph::GraphNode> {
        let mut node = audio_engine::modules::sequencer::SequencerNode::default();
        if let Some(nd) = state {
            self.apply_state_to_audio_node(&mut node, nd);
        }
        Box::new(node)
    }

    fn plugin(&self, _: &mut App) {
        // Systems are registered by UniversalSequencerPlugin::build() to avoid duplicates.
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        use bevy::ui::{Display, FlexDirection, Val};

        const SEQUENCER_ROOT_PADDING_PX: f32 = 8.0;
        const SEQUENCER_ROOT_BORDER_PX: f32 = 1.0;
        const SEQUENCER_ROOT_RADIUS_PX: f32 = 6.0;
        const SEQUENCER_ROOT_ROW_GAP_PX: f32 = 4.0;

        crate::ui::widgets::blocks_lens::spawn_blocks_lens_and_actions(
            commands,
            parent,
            "Universal Sequencer",
        );

        // Top-align `NodeContent` with `NodeOutputContainer` so compact track lane `k` centers at
        // exact `17.5 + 32.0 * k` px — subpixel 1:1 horizontal alignment with output port `k`.
        commands
            .entity(parent)
            .entry::<Node>()
            .and_modify(|mut node| {
                node.align_self = AlignSelf::FlexStart;
                node.justify_content = JustifyContent::FlexStart;
                node.padding.top = Val::Px(0.0);
                node.padding.bottom = Val::Px(2.0);
            });

        commands.entity(parent).with_children(|p| {
            build_compact_sequencer_overview(p);

            p.spawn((
                Node {
                    display: Display::None,
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    padding: UiRect::all(Val::Px(SEQUENCER_ROOT_PADDING_PX)),
                    border: UiRect::all(Val::Px(SEQUENCER_ROOT_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(SEQUENCER_ROOT_RADIUS_PX)),
                    row_gap: Val::Px(SEQUENCER_ROOT_ROW_GAP_PX),
                    ..default()
                },
                BackgroundColor(Theme::OLED_BG),
                BorderColor::from(Theme::OLED_BORDER),
                SequencerRoot,
                crate::ui::widgets::expansion::ParameterItem {
                    param_name: "sequencer_ui".to_string(),
                    expanded_height: 0.0,
                },
                UniversalSequencerPortState::default(),
                SequencerGridSettings { step_count: 16 },
                SequencerUIState::default(),
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .with_children(|container| {
                build_transport_row(container);
                build_sequencer_grid_and_automation(container);
            });
        });
    }
}

/// Spawns a recessed OLED compact step matrix (`1..=8` dynamic track rows × 16 touchable steps
/// plus a 1:1 spare-port-aligned Rhythm/Meter bar: `1/16`, `1/8T` Triplets, `1/16T`, `7/8`, `Euclid`)
/// pitched at exact `32.0 px` per lane (`24.0 px` row + `8.0 px` gap, first center `17.50 px`)
/// so every track row AND the footer bar align horizontally to `< 0.5 px` with every output jack.
fn build_compact_sequencer_overview(parent: &mut ChildSpawnerCommands) {
    const TRACK_LABELS: [&str; MAX_COMPACT_TRACK_ROWS] =
        ["DRM", "SY1", "SY2", "SY3", "SY4", "SY5", "SY6", "SY7"];
    const COMPACT_STEP_COUNT: usize = 16;
    const COMPACT_OLED_BORDER_PX: f32 = 1.5;
    const COMPACT_OLED_RADIUS_PX: f32 = 6.0;
    const COMPACT_OLED_PAD_X_PX: f32 = 6.5;
    const COMPACT_OLED_PAD_Y_PX: f32 = 4.0;
    const COMPACT_ROW_HEIGHT_PX: f32 = 24.0;
    const COMPACT_ROW_GAP_PX: f32 = 8.0;
    const COMPACT_LED_HEIGHT_PX: f32 = 19.5;
    const COMPACT_LED_WIDTH_PX: f32 = 9.5;
    const COMPACT_CELL_IDLE_BG: Color = Color::srgb(0.13, 0.15, 0.20);
    const COMPACT_BADGE_ALPHA: f32 = 0.20;
    parent
        .spawn((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(
                    Val::Px(COMPACT_OLED_PAD_X_PX),
                    Val::Px(COMPACT_OLED_PAD_Y_PX),
                ),
                margin: UiRect::ZERO,
                row_gap: Val::Px(COMPACT_ROW_GAP_PX),
                border: UiRect::all(Val::Px(COMPACT_OLED_BORDER_PX)),
                border_radius: BorderRadius::all(Val::Px(COMPACT_OLED_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(Theme::OLED_BG),
            BorderColor::from(Theme::OLED_BORDER),
            crate::ui::theme::FixedThemeSurface,
            SequencerCompactOverview,
            crate::ui::widgets::expansion::ParameterItem {
                param_name: "sequencer_compact".to_string(),
                expanded_height: 0.0,
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|card| {
            for (track_idx, label) in TRACK_LABELS.iter().enumerate() {
                let accent = compact_track_accent(track_idx);
                let initial_display = if track_idx < MIN_COMPACT_TRACK_ROWS {
                    Display::Flex
                } else {
                    Display::None
                };
                card.spawn((
                    Node {
                        display: initial_display,
                        height: Val::Px(COMPACT_ROW_HEIGHT_PX),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(2.0),
                        ..default()
                    },
                    SequencerCompactTrackRow { track: track_idx },
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .with_children(|row| {
                    row.spawn((
                        Node {
                            width: Val::Px(30.0),
                            height: Val::Px(COMPACT_LED_HEIGHT_PX),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            margin: UiRect::right(Val::Px(4.0)),
                            border: UiRect::left(Val::Px(2.0)),
                            border_radius: BorderRadius::all(Val::Px(3.0)),
                            ..default()
                        },
                        BackgroundColor(accent.with_alpha(COMPACT_BADGE_ALPHA)),
                        BorderColor::from(accent),
                        crate::ui::theme::FixedThemeSurface,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                        Transform::default(),
                        GlobalTransform::default(),
                    ))
                    .with_children(|badge| {
                        badge.spawn((
                            Text::new(*label),
                            TextFont {
                                font_size: bevy::text::FontSize::Px(9.2),
                                ..default()
                            },
                            TextColor(accent),
                            crate::ui::theme::FixedThemeSurface,
                            Pickable::IGNORE,
                            bevy::ui::FocusPolicy::Pass,
                        ));
                    });
                    for step_idx in 0..COMPACT_STEP_COUNT {
                        row.spawn((
                            Button,
                            Node {
                                width: Val::Px(COMPACT_LED_WIDTH_PX),
                                height: Val::Px(COMPACT_LED_HEIGHT_PX),
                                margin: UiRect::right(beat_margin_for_step(
                                    step_idx,
                                    COMPACT_STEP_COUNT,
                                )),
                                border_radius: BorderRadius::all(Val::Px(2.5)),
                                ..default()
                            },
                            BackgroundColor(COMPACT_CELL_IDLE_BG),
                            crate::ui::theme::FixedThemeSurface,
                            SequencerCompactStepCell {
                                track: track_idx,
                                step: step_idx,
                            },
                            Interaction::None,
                            bevy::ui::FocusPolicy::Block,
                            Transform::default(),
                            GlobalTransform::default(),
                        ));
                    }
                });
            }

            // Spare-port-aligned Rhythm / Triplet / Polymeter bar (`17.5 + 32.0 * N` exact center!)
            spawn_rhythm_division_strip(card, COMPACT_ROW_HEIGHT_PX);
        });
}

fn spawn_rhythm_division_strip(parent: &mut ChildSpawnerCommands, height_px: f32) {
    parent
        .spawn((
            Node {
                height: Val::Px(height_px),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(4.0),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .with_children(|bar| {
            bar.spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(3.5),
                    ..default()
                },
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ))
            .with_children(|pills| {
                for preset in SequencerDivisionPreset::ALL {
                    let is_default = preset == SequencerDivisionPreset::Sixteenth;
                    pills
                        .spawn((
                            Button,
                            Node {
                                height: Val::Px(19.0),
                                padding: UiRect::axes(Val::Px(6.5), Val::Px(2.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(3.5)),
                                ..default()
                            },
                            BackgroundColor(if is_default {
                                Color::srgb(0.76, 0.48, 0.14)
                            } else {
                                Color::srgb(0.14, 0.16, 0.21)
                            }),
                            BorderColor::from(Color::srgb(0.24, 0.28, 0.36)),
                            crate::ui::theme::FixedThemeSurface,
                            SequencerRhythmPresetButton { preset },
                            Interaction::None,
                            bevy::ui::FocusPolicy::Block,
                            Transform::default(),
                            GlobalTransform::default(),
                        ))
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new(preset.label()),
                                TextFont {
                                    font_size: bevy::text::FontSize::Px(9.0),
                                    ..default()
                                },
                                TextLayout::no_wrap(),
                                TextColor(if is_default {
                                    Color::WHITE
                                } else {
                                    Color::srgb(0.76, 0.81, 0.89)
                                }),
                                crate::ui::theme::FixedThemeSurface,
                                Pickable::IGNORE,
                                bevy::ui::FocusPolicy::Pass,
                            ));
                        });
                }
            });
        });
}

/// Builds the borderless transport header and mode selector strip in two structured rows.
fn build_transport_row(container: &mut ChildSpawnerCommands) {
    use bevy::ui::{AlignItems, FlexDirection, Val};

    const SEQ_TOOLBAR_BG: Color = Color::srgb(0.065, 0.072, 0.09);

    container
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(8.0),
                align_items: AlignItems::Center,
                padding: UiRect::all(Val::Px(4.0)),
                border: UiRect::ZERO,
                border_radius: BorderRadius::all(Val::Px(5.0)),
                ..default()
            },
            BackgroundColor(SEQ_TOOLBAR_BG),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|row| {
            build_play_and_clear_buttons(row);
            build_pattern_selectors(row);
            build_bpm_controls(row);
            build_length_controls(row);
            build_groove_knob(row);
        });

    container
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(4.0),
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(6.0), Val::Px(3.0)),
                border: UiRect::ZERO,
                border_radius: BorderRadius::all(Val::Px(5.0)),
                ..default()
            },
            BackgroundColor(SEQ_TOOLBAR_BG),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|mode_row| {
            build_view_mode_selectors(mode_row);
            spawn_rhythm_division_strip(mode_row, 22.0);
        });
}

/// Shared transport-row button height (`px`) so `PLAY`, `CLEAR`, pattern `A..D`, BPM, and `Len` align flush.
const SEQ_CTRL_HEIGHT_PX: f32 = 24.0;
/// Shared button corner radius (`px`) across sequencer transport and mode strips.
const SEQ_CTRL_RADIUS_PX: f32 = 3.5;
/// Shared mode-selector button height (`px`), matching `spawn_rhythm_division_strip`.
const SEQ_MODE_HEIGHT_PX: f32 = 22.0;
/// Minimum width (`px`) keeping the 11 `SequencerViewMode` buttons visually balanced.
const SEQ_MODE_MIN_WIDTH_PX: f32 = 34.0;

/// Builds Play and Clear buttons.
fn build_play_and_clear_buttons(row: &mut ChildSpawnerCommands) {
    use bevy::ui::{AlignItems, JustifyContent, Val};

    // Play Button
    row.spawn((
        Button,
        Node {
            height: Val::Px(SEQ_CTRL_HEIGHT_PX),
            min_width: Val::Px(46.0),
            padding: UiRect::horizontal(Val::Px(8.0)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(SEQ_CTRL_RADIUS_PX)),
            ..default()
        },
        BackgroundColor(Theme::OLED_SURFACE),
        BorderColor::from(Theme::BORDER_NODE),
        SequencerPlayButton,
        Interaction::default(),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ))
    .with_children(|btn| {
        crate::ui::widgets::svg_icons::spawn_svg_icon(
            btn,
            crate::ui::widgets::svg_icons::SvgIconKind::PlayTriangle,
            11.5,
            Theme::TEXT_PRIMARY,
        );
    });
    // Clear Button
    row.spawn((
        Button,
        Node {
            height: Val::Px(SEQ_CTRL_HEIGHT_PX),
            padding: UiRect::horizontal(Val::Px(7.0)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(SEQ_CTRL_RADIUS_PX)),
            ..default()
        },
        BackgroundColor(Theme::OLED_SURFACE),
        BorderColor::from(Theme::BORDER_NODE),
        SequencerClearButton,
        Interaction::default(),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ))
    .with_children(|btn| {
        btn.spawn((
            Text::new("CLEAR"),
            TextFont {
                font_size: bevy::text::FontSize::Px(10.0),
                ..default()
            },
            TextLayout::no_wrap(),
            TextColor(Theme::TEXT_PRIMARY),
        ));
    });
}

/// Builds view mode selector buttons (Gate, Velocity, Pitch, etc.).
fn build_view_mode_selectors(row: &mut ChildSpawnerCommands) {
    use bevy::ui::{AlignItems, FlexDirection, JustifyContent, Val};

    row.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(2.0),
            align_items: AlignItems::Center,
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ))
    .with_children(|modes| {
        for mode in [
            SequencerViewMode::Gate,
            SequencerViewMode::Velocity,
            SequencerViewMode::Pitch,
            SequencerViewMode::Duration,
            SequencerViewMode::Probability,
            SequencerViewMode::Ratchet,
            SequencerViewMode::Nudge,
            SequencerViewMode::CV1,
            SequencerViewMode::CV2,
            SequencerViewMode::Jump,
            SequencerViewMode::Reverse,
        ] {
            modes
                .spawn((
                    Button,
                    Node {
                        height: Val::Px(SEQ_MODE_HEIGHT_PX),
                        min_width: Val::Px(SEQ_MODE_MIN_WIDTH_PX),
                        padding: UiRect::axes(Val::Px(5.0), Val::Px(2.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(SEQ_CTRL_RADIUS_PX)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Theme::OLED_SURFACE),
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                    BorderColor::from(Theme::BORDER_NODE),
                    SequencerViewModeButton { mode },
                    Interaction::default(),
                ))
                .with_children(|btn| {
                    btn.spawn((
                        Text::new(mode.label()),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(9.5),
                            ..default()
                        },
                        TextLayout::no_wrap(),
                        TextColor(Theme::TEXT_PRIMARY),
                    ));
                });
        }
    });
}

/// Builds pattern selector buttons (A, B, C, D).
fn build_pattern_selectors(row: &mut ChildSpawnerCommands) {
    use bevy::ui::{AlignItems, FlexDirection, JustifyContent, Val};

    row.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(2.0),
            align_items: AlignItems::Center,
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ))
    .with_children(|patterns| {
        for i in 0..4 {
            let label = ["A", "B", "C", "D"][i];
            patterns
                .spawn((
                    Button,
                    Node {
                        width: Val::Px(SEQ_CTRL_HEIGHT_PX),
                        height: Val::Px(SEQ_CTRL_HEIGHT_PX),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(SEQ_CTRL_RADIUS_PX)),
                        ..default()
                    },
                    BackgroundColor(Theme::OLED_SURFACE),
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                    BorderColor::from(Theme::BORDER_NODE),
                    SequencerPatternButton { index: i },
                    Interaction::default(),
                ))
                .with_children(|btn| {
                    btn.spawn((
                        Text::new(label),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(10.0),
                            ..default()
                        },
                        TextLayout::no_wrap(),
                        TextColor(Theme::TEXT_PRIMARY),
                    ));
                });
        }
    });
}

/// BPM arrow button size constants.
const BPM_ARROW_WIDTH: f32 = 22.0;
const BPM_ARROW_HEIGHT: f32 = SEQ_CTRL_HEIGHT_PX;
const BPM_DISPLAY_WIDTH: f32 = 48.0;

/// Spawns a BPM increment/decrement arrow button.
fn spawn_bpm_arrow_button(
    parent: &mut ChildSpawnerCommands,
    icon: crate::ui::widgets::svg_icons::SvgIconKind,
    increment: bool,
) {
    use bevy::ui::{AlignItems, JustifyContent, Val};

    parent
        .spawn((
            Button,
            Node {
                width: Val::Px(BPM_ARROW_WIDTH),
                height: Val::Px(BPM_ARROW_HEIGHT),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(SEQ_CTRL_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(Theme::OLED_SURFACE),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            BorderColor::from(Theme::BORDER_NODE),
            SequencerBpmArrow { increment },
        ))
        .with_children(|btn| {
            crate::ui::widgets::svg_icons::spawn_svg_icon(btn, icon, 11.0, Theme::TEXT_SECONDARY);
        });
}

/// Spawns the BPM value display element backed by [`vut::DirectNumericEntry`].
fn spawn_bpm_value_display(parent: &mut ChildSpawnerCommands) {
    use bevy::ui::{AlignItems, JustifyContent, Val};

    parent
        .spawn((
            Button,
            Node {
                width: Val::Px(BPM_DISPLAY_WIDTH),
                height: Val::Px(BPM_ARROW_HEIGHT),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(SEQ_CTRL_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(Theme::BACKGROUND_DARK),
            BorderColor::from(Theme::BORDER_NODE),
            SequencerBpmDisplay,
            vut::DirectNumericEntry::default(),
            Interaction::default(),
        ))
        .with_children(|display| {
            display.spawn((
                Text::new("120.0"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(11.0),
                    ..default()
                },
                TextLayout::no_wrap(),
                TextColor(Theme::ACCENT_PRIMARY),
                BpmValueLabel,
            ));
        });
}

/// Builds BPM controls (decrement arrow, display, increment arrow).
fn build_bpm_controls(row: &mut ChildSpawnerCommands) {
    use bevy::ui::{AlignItems, FlexDirection, Val};

    row.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(2.0),
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ))
    .with_children(|bpm_grp| {
        spawn_bpm_arrow_button(
            bpm_grp,
            crate::ui::widgets::svg_icons::SvgIconKind::ChevronLeft,
            false,
        );
        spawn_bpm_value_display(bpm_grp);
        spawn_bpm_arrow_button(
            bpm_grp,
            crate::ui::widgets::svg_icons::SvgIconKind::ChevronRight,
            true,
        );
    });
}

/// Builds length selector controls (16, 32, 64).
fn build_length_controls(row: &mut ChildSpawnerCommands) {
    use bevy::ui::{AlignItems, FlexDirection, JustifyContent, Val};

    row.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(3.0),
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ))
    .with_children(|len_grp| {
        len_grp.spawn((
            Text::new("Len"),
            TextFont {
                font_size: bevy::text::FontSize::Px(10.0),
                ..default()
            },
            TextLayout::no_wrap(),
            TextColor(Theme::TEXT_SECONDARY),
        ));

        for len in [16, 32, 64] {
            len_grp
                .spawn((
                    Button,
                    Node {
                        width: Val::Px(26.0),
                        height: Val::Px(SEQ_CTRL_HEIGHT_PX),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(SEQ_CTRL_RADIUS_PX)),
                        ..default()
                    },
                    BackgroundColor(if len == 16 {
                        Theme::ACCENT_PRIMARY
                    } else {
                        Theme::OLED_SURFACE
                    }), // Default highlight
                    BorderColor::from(Theme::BORDER_NODE),
                    SequencerLengthButton { length: len },
                ))
                .with_children(|btn| {
                    btn.spawn((
                        Text::new(len.to_string()),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(10.0),
                            ..default()
                        },
                        TextLayout::no_wrap(),
                        TextColor(if len == 16 {
                            Theme::TEXT_DARK
                        } else {
                            Theme::TEXT_PRIMARY
                        }),
                    ));
                });
        }
    });
}

/// Builds the interactive groove/swing control (click to step 25%, vertical drag for fine sweep).
fn build_groove_knob(row: &mut ChildSpawnerCommands) {
    use bevy::ui::{AlignItems, FlexDirection, JustifyContent, Val};

    const GROOVE_KNOB_SIZE_PX: f32 = 26.0;
    const GROOVE_KNOB_BORDER_PX: f32 = 2.5;
    const GROOVE_READOUT_WIDTH_PX: f32 = 32.0;

    row.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(4.0),
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ))
    .with_children(|container| {
        container.spawn((
            Button,
            Node {
                width: Val::Px(GROOVE_KNOB_SIZE_PX),
                height: Val::Px(GROOVE_KNOB_SIZE_PX),
                border: UiRect::all(Val::Px(GROOVE_KNOB_BORDER_PX)),
                border_radius: BorderRadius::MAX,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Theme::BACKGROUND_DARK),
            BorderColor::from(Theme::BORDER_HIGHLIGHT),
            DetailElement,
            SequencerGrooveKnob,
            Knob {
                label: "GROOVE".to_string(),
                param_name: "groove_amount".to_string(),
                min: 0.0,
                max: 1.0,
                value: 0.0,
                effective_value: 0.0,
                default_value: 0.0,
            },
            Interaction::default(),
            bevy::ui::FocusPolicy::Block,
        ));

        container.spawn((
            Text::new("0%"),
            TextFont {
                font_size: bevy::text::FontSize::Px(10.0),
                ..default()
            },
            TextLayout::no_wrap(),
            TextColor(Theme::TEXT_SECONDARY),
            Node {
                width: Val::Px(GROOVE_READOUT_WIDTH_PX),
                ..default()
            },
            SequencerGrooveValueLabel,
        ));

        container.spawn((
            Text::new("SWG"),
            TextFont {
                font_size: bevy::text::FontSize::Px(9.5),
                ..default()
            },
            TextColor(Theme::TEXT_SECONDARY),
        ));
    });
}

/// Builds the sequencer grid and automation lane.
fn build_sequencer_grid_and_automation(container: &mut ChildSpawnerCommands) {
    use bevy::ui::{AlignItems, FlexDirection, Val};

    // dynamic sequencer grid
    container.spawn((
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(2.0),
            ..default()
        },
        SequencerGrid,
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));

    // automation lane (hidden by default or empty until populated)
    container.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            width: Val::Percent(100.0),
            height: Val::Px(40.0), // Fixed height for lane
            margin: UiRect::top(Val::Px(4.0)),
            align_items: AlignItems::FlexEnd, // Bars grow up from bottom
            column_gap: Val::Px(2.0),
            ..default()
        },
        SequencerAutomationLane,
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));
}

/// `UniversalSequencerPlugin` struct.
#[derive(Debug)]
pub struct UniversalSequencerPlugin;

impl Plugin for UniversalSequencerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BpmInteractionState>()
            .init_resource::<StepInteractionState>()
            .init_resource::<GrooveInteractionState>()
            .add_systems(
                Update,
                (
                    handle_play_interaction,
                    handle_sequencer_step_interactions,
                    handle_automation_lane_drag,
                    handle_pattern_interactions,
                    handle_clear_interaction,
                    handle_sequencer_length_interactions,
                    handle_view_mode_interactions,
                    handle_euclidean_generator_interactions,
                    handle_mutate_generator_interactions,
                    handle_playback_direction_interactions,
                    handle_arpmode_interactions,
                    handle_track_interactions,
                    update_length_button_visuals,
                    update_view_mode_button_visuals,
                    update_step_button_visuals,
                ),
            )
            .add_systems(
                Update,
                (
                    update_pattern_button_visuals,
                    update_track_button_visuals,
                    handle_bpm_arrows,
                    handle_bpm_drag,
                    handle_bpm_motion,
                    handle_step_motion,
                    handle_groove_drag,
                    handle_groove_motion,
                    update_groove_knob_visuals,
                    handle_bpm_input,
                ),
            )
            .add_systems(
                Update,
                (
                    update_bpm_display,
                    manage_dynamic_ports
                        .into_configs()
                        .before(crate::audio::backend::sync_audio_graph),
                    update_sequencer_grid,
                    handle_compact_sequencer_interactions,
                    sync_sequencer_compact_track_rows,
                    update_sequencer_compact_visuals
                        .after(sync_sequencer_compact_track_rows)
                        .after(handle_compact_sequencer_interactions),
                    update_automation_lane,
                    update_automation_bar_visuals,
                ),
            );
    }
}
