//! Entity spawner for the redesigned, uncluttered `TonaRack` FM synthesizer card UI.

use audio_engine::{
    graph::{GraphNode, ParameterDefinition},
    modules::fm::{FM_CARRIERS, FM_FACTORY_PRESETS, FmPresetCategory},
};
use bevy::prelude::*;
use vut::{Button, Interaction};

use super::{
    ACCENT_ACTIVE_BG, ACCENT_ACTIVE_TEXT, CARRIER_BADGE_COLOR, FM_ALGORITHM_COUNT,
    FM_OPERATOR_COUNT, FmAlgoButton, FmAlgoCaptionText, FmAuditionButton, FmCategoryChip,
    FmOpRoleBadgeText, FmPanelState, FmPanelTab, FmPresetActionButton, FmPresetDescText,
    FmPresetListContainer, FmPresetRowButton, FmPresetTitleText, FmTabButton, FmTabContent,
    MODULATOR_BADGE_COLOR, OLED_TEXT_MUTED, OLED_TEXT_PRIMARY, fm_algo_name,
    fm_algo_topology_label,
};
use crate::ui::{
    auto_builder::{
        KNOB_GRID_COLUMN_GAP_PX, KNOB_GRID_ROW_GAP_PX, MAX_PARAMETER_ROW_WIDTH_PX, NodeKnobGrid,
        NodeParameterContainer, spawn_parameter_widget,
    },
    theme::Theme,
};

const PANEL_WIDTH_PX: f32 = 304.0;
const SECTION_GAP_PX: f32 = 7.0;
const CHIP_RADIUS_PX: f32 = 5.0;
const OLED_RADIUS_PX: f32 = 6.0;
const PRESET_LIST_MAX_HEIGHT_PX: f32 = 164.0;

const CORE_MACRO_PARAMS: [&str; 4] = ["fm_depth", "feedback", "cutoff", "gain"];
const MOD_TAB_KNOB_PARAMS: [&str; 8] = [
    "resonance",
    "stereo_spread",
    "glide",
    "pitch",
    "mod_env_amount",
    "cross_mod_depth",
    "lfo_rate",
    "lfo_depth",
];
const MOD_TAB_ENUM_PARAMS: [&str; 2] = ["lfo_shape", "lfo_dest"];
const MOD_TAB_TOGGLE_PARAMS: [&str; 1] = ["lfo_sync"];
const MATRIX_CARRIER_PARAMS: [&str; 4] = ["carrier_1", "carrier_2", "carrier_3", "carrier_4"];

const OP_PARAM_NAMES: [[&str; 6]; FM_OPERATOR_COUNT] = [
    [
        "op1_ratio",
        "op1_level",
        "op1_attack",
        "op1_decay",
        "op1_sustain",
        "op1_release",
    ],
    [
        "op2_ratio",
        "op2_level",
        "op2_attack",
        "op2_decay",
        "op2_sustain",
        "op2_release",
    ],
    [
        "op3_ratio",
        "op3_level",
        "op3_attack",
        "op3_decay",
        "op3_sustain",
        "op3_release",
    ],
    [
        "op4_ratio",
        "op4_level",
        "op4_attack",
        "op4_decay",
        "op4_sustain",
        "op4_release",
    ],
];

const OP_SHORT_LABELS: [&str; 6] = ["Ratio", "Level", "Attack", "Decay", "Sustain", "Release"];

/// Builds the clean, tabbed, preset-driven FM Synth module UI inside `parent`.
pub fn build_fm_synth_ui(commands: &mut Commands, parent: Entity, node: &dyn GraphNode) {
    crate::ui::widgets::blocks_lens::spawn_blocks_lens_and_actions(commands, parent, "FM");

    let params = node.parameters();
    let root = commands
        .spawn((
            FmPanelState::default(),
            NodeParameterContainer,
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Stretch,
                row_gap: Val::Px(SECTION_GAP_PX),
                width: Val::Px(PANEL_WIDTH_PX),
                padding: UiRect::horizontal(Val::Px(2.0)),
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
    commands.entity(parent).add_child(root);

    spawn_preset_header(commands, root);
    spawn_category_strip(commands, root);
    spawn_collapsible_preset_list(commands, root);
    spawn_algorithm_oled_strip(commands, root);
    spawn_core_macro_strip(commands, root, &params);
    spawn_detail_tab_bar(commands, root);
    spawn_detail_tab_bodies(commands, root, &params);
}

fn find_param<'a>(
    params: &'a [ParameterDefinition],
    name: &str,
) -> Option<&'a ParameterDefinition> {
    params.iter().find(|p| p.name == name)
}

fn spawn_param_with_label(
    commands: &mut Commands,
    container: Entity,
    params: &[ParameterDefinition],
    name: &str,
    label_override: Option<&str>,
) {
    let Some(base) = find_param(params, name) else {
        return;
    };
    if let Some(label) = label_override {
        let mut copy = base.clone();
        copy.label = String::from(label);
        spawn_parameter_widget(commands, container, &copy);
    } else {
        spawn_parameter_widget(commands, container, base);
    }
}

fn spawn_preset_header(commands: &mut Commands, root: Entity) {
    let header_col = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(6.0)),
                border_radius: BorderRadius::all(Val::Px(OLED_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(Theme::OLED_SURFACE),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .id();
    commands.entity(root).add_child(header_col);

    let bar = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                width: Val::Percent(100.0),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .id();
    commands.entity(header_col).add_child(bar);

    spawn_compact_icon_btn(
        commands,
        bar,
        crate::ui::widgets::svg_icons::SvgIconKind::ChevronLeft,
        FmPresetActionButton::Prev,
    );

    let title_btn = commands
        .spawn((
            FmPresetActionButton::ToggleList,
            Button,
            Interaction::None,
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                height: Val::Px(24.0),
                padding: UiRect::horizontal(Val::Px(8.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                border_radius: BorderRadius::all(Val::Px(CHIP_RADIUS_PX)),
                overflow: Overflow::clip_x(),
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.07)),
        ))
        .with_children(|p| {
            p.spawn((
                FmPresetTitleText,
                Text::new("Init 4-Op Patch"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(11.5),
                    ..default()
                },
                TextColor(OLED_TEXT_PRIMARY),
                Pickable::IGNORE,
            ));
            crate::ui::widgets::svg_icons::spawn_svg_icon(
                p,
                crate::ui::widgets::svg_icons::SvgIconKind::ChevronDown,
                11.0,
                OLED_TEXT_MUTED,
            );
        })
        .id();
    commands.entity(bar).add_child(title_btn);

    spawn_compact_icon_btn(
        commands,
        bar,
        crate::ui::widgets::svg_icons::SvgIconKind::ChevronRight,
        FmPresetActionButton::Next,
    );

    let play_btn = commands
        .spawn((
            FmAuditionButton::default(),
            Button,
            Interaction::None,
            Node {
                height: Val::Px(24.0),
                padding: UiRect::horizontal(Val::Px(7.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(CHIP_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.95, 0.68, 0.24, 0.18)),
        ))
        .with_children(|p| {
            p.spawn((
                Text::new("Play"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(10.0),
                    ..default()
                },
                TextColor(CARRIER_BADGE_COLOR),
                Pickable::IGNORE,
            ));
        })
        .id();
    commands.entity(bar).add_child(play_btn);

    let desc = commands
        .spawn((
            FmPresetDescText,
            Text::new("Select a preset or pick an algorithm below"),
            TextFont {
                font_size: bevy::text::FontSize::Px(9.5),
                ..default()
            },
            TextColor(OLED_TEXT_MUTED),
            Pickable::IGNORE,
        ))
        .id();
    commands.entity(header_col).add_child(desc);
}

fn spawn_compact_icon_btn(
    commands: &mut Commands,
    parent: Entity,
    icon: crate::ui::widgets::svg_icons::SvgIconKind,
    action: FmPresetActionButton,
) {
    let btn = commands
        .spawn((
            action,
            Button,
            Interaction::None,
            Node {
                width: Val::Px(22.0),
                height: Val::Px(24.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(CHIP_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.08)),
        ))
        .with_children(|p| {
            crate::ui::widgets::svg_icons::spawn_svg_icon(p, icon, 11.5, OLED_TEXT_PRIMARY);
        })
        .id();
    commands.entity(parent).add_child(btn);
}

fn spawn_category_strip(commands: &mut Commands, root: Entity) {
    let row = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(4.0),
                row_gap: Val::Px(4.0),
                justify_content: JustifyContent::FlexStart,
                width: Val::Percent(100.0),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .id();
    commands.entity(root).add_child(row);

    spawn_single_category_chip(commands, row, None, "All", true);
    for cat in FmPresetCategory::ALL {
        spawn_single_category_chip(commands, row, Some(cat), cat.label(), false);
    }
}

fn spawn_single_category_chip(
    commands: &mut Commands,
    row: Entity,
    category: Option<FmPresetCategory>,
    label: &str,
    initially_active: bool,
) {
    let bg = if initially_active {
        ACCENT_ACTIVE_BG
    } else {
        Theme::CHASSIS_KEYCAP
    };
    let fg = if initially_active {
        ACCENT_ACTIVE_TEXT
    } else {
        Theme::INK_PRIMARY
    };
    let chip = commands
        .spawn((
            FmCategoryChip { category },
            Button,
            Interaction::None,
            Node {
                height: Val::Px(20.0),
                padding: UiRect::horizontal(Val::Px(7.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(4.0)),
                ..default()
            },
            BackgroundColor(bg),
        ))
        .with_children(|p| {
            p.spawn((
                Text::new(label),
                TextFont {
                    font_size: bevy::text::FontSize::Px(9.5),
                    ..default()
                },
                TextColor(fg),
                Pickable::IGNORE,
            ));
        })
        .id();
    commands.entity(row).add_child(chip);
}

fn spawn_collapsible_preset_list(commands: &mut Commands, root: Entity) {
    let list = commands
        .spawn((
            FmPresetListContainer,
            Node {
                display: Display::None,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                padding: UiRect::all(Val::Px(5.0)),
                max_height: Val::Px(PRESET_LIST_MAX_HEIGHT_PX),
                overflow: Overflow::scroll_y(),
                border_radius: BorderRadius::all(Val::Px(OLED_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(Theme::OLED_SURFACE),
        ))
        .id();
    commands.entity(root).add_child(list);

    for (idx, preset) in FM_FACTORY_PRESETS.iter().enumerate() {
        let row = commands
            .spawn((
                FmPresetRowButton { preset_idx: idx },
                Button,
                Interaction::None,
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    height: Val::Px(22.0),
                    padding: UiRect::horizontal(Val::Px(7.0)),
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.05)),
            ))
            .with_children(|p| {
                p.spawn((
                    Text::new(preset.name),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(10.5),
                        ..default()
                    },
                    TextColor(OLED_TEXT_PRIMARY),
                    Pickable::IGNORE,
                ));
                p.spawn((
                    Text::new(preset.category.label()),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(9.0),
                        ..default()
                    },
                    TextColor(CARRIER_BADGE_COLOR),
                    Pickable::IGNORE,
                ));
            })
            .id();
        commands.entity(list).add_child(row);
    }
}

fn spawn_algorithm_oled_strip(commands: &mut Commands, root: Entity) {
    let box_ent = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(5.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(6.0)),
                border_radius: BorderRadius::all(Val::Px(OLED_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(Theme::OLED_BG),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .id();
    commands.entity(root).add_child(box_ent);

    let caption = commands
        .spawn((
            FmAlgoCaptionText,
            Text::new(format!(
                "ALG 1 · {}  ({})",
                fm_algo_name(0),
                fm_algo_topology_label(0)
            )),
            TextFont {
                font_size: bevy::text::FontSize::Px(10.0),
                ..default()
            },
            TextColor(OLED_TEXT_PRIMARY),
            Pickable::IGNORE,
        ))
        .id();
    commands.entity(box_ent).add_child(caption);

    let btn_row = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(4.0),
                width: Val::Percent(100.0),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .id();
    commands.entity(box_ent).add_child(btn_row);

    for idx in 0..FM_ALGORITHM_COUNT {
        let active = idx == 0;
        let bg = if active {
            ACCENT_ACTIVE_BG
        } else {
            Color::srgba(1.0, 1.0, 1.0, 0.08)
        };
        let fg = if active {
            ACCENT_ACTIVE_TEXT
        } else {
            OLED_TEXT_PRIMARY
        };
        let btn = commands
            .spawn((
                FmAlgoButton {
                    algo_idx: idx as u8,
                },
                Button,
                Interaction::None,
                Node {
                    flex_grow: 1.0,
                    height: Val::Px(21.0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    ..default()
                },
                BackgroundColor(bg),
            ))
            .with_children(|p| {
                p.spawn((
                    Text::new(format!("{}", idx + 1)),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(10.0),
                        ..default()
                    },
                    TextColor(fg),
                    Pickable::IGNORE,
                ));
            })
            .id();
        commands.entity(btn_row).add_child(btn);
    }
}

fn spawn_core_macro_strip(commands: &mut Commands, root: Entity, params: &[ParameterDefinition]) {
    let grid = commands
        .spawn((
            NodeKnobGrid,
            Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::NoWrap,
                align_items: AlignItems::FlexStart,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(KNOB_GRID_COLUMN_GAP_PX),
                width: Val::Percent(100.0),
                max_width: Val::Px(MAX_PARAMETER_ROW_WIDTH_PX.max(PANEL_WIDTH_PX)),
                padding: UiRect::vertical(Val::Px(2.0)),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .id();
    commands.entity(root).add_child(grid);

    let labels = ["Depth", "Feedback", "Cutoff", "Gain"];
    for (name, label) in CORE_MACRO_PARAMS.iter().zip(labels.iter()) {
        spawn_param_with_label(commands, grid, params, name, Some(label));
    }
}

fn spawn_detail_tab_bar(commands: &mut Commands, root: Entity) {
    let row = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(3.0),
                width: Val::Percent(100.0),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .id();
    commands.entity(root).add_child(row);

    let initial_carriers = FM_CARRIERS[0];
    for tab in FmPanelTab::ALL {
        let active = tab == FmPanelTab::Op1;
        let bg = if active {
            Theme::CHASSIS_KEYCAP_ACTIVE
        } else {
            Theme::CHASSIS_KEYCAP
        };
        let fg = if active {
            ACCENT_ACTIVE_TEXT
        } else {
            Theme::INK_PRIMARY
        };
        let op_idx = match tab {
            FmPanelTab::Op1 => Some(0),
            FmPanelTab::Op2 => Some(1),
            FmPanelTab::Op3 => Some(2),
            FmPanelTab::Op4 => Some(3),
            FmPanelTab::Mod | FmPanelTab::Matrix => None,
        };
        let btn = commands
            .spawn((
                FmTabButton { tab },
                Button,
                Interaction::None,
                Node {
                    flex_grow: 1.0,
                    height: Val::Px(23.0),
                    column_gap: Val::Px(2.0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    ..default()
                },
                BackgroundColor(bg),
            ))
            .with_children(|p| {
                p.spawn((
                    Text::new(tab.label()),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(9.5),
                        ..default()
                    },
                    TextColor(fg),
                    Pickable::IGNORE,
                ));
                if let Some(i) = op_idx {
                    let is_c = initial_carriers[i];
                    p.spawn((
                        FmOpRoleBadgeText { op_index: i },
                        Text::new(if is_c { "C" } else { "M" }),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(8.5),
                            ..default()
                        },
                        TextColor(if is_c {
                            CARRIER_BADGE_COLOR
                        } else {
                            MODULATOR_BADGE_COLOR
                        }),
                        Pickable::IGNORE,
                    ));
                }
            })
            .id();
        commands.entity(row).add_child(btn);
    }
}

fn spawn_detail_tab_bodies(commands: &mut Commands, root: Entity, params: &[ParameterDefinition]) {
    // Operator 1..4 tabs: only 6 crisp knobs visible per tab
    let op_tabs = [
        FmPanelTab::Op1,
        FmPanelTab::Op2,
        FmPanelTab::Op3,
        FmPanelTab::Op4,
    ];
    for (op_idx, tab) in op_tabs.into_iter().enumerate() {
        let body = spawn_tab_body_container(commands, root, tab, tab == FmPanelTab::Op1);
        let grid = spawn_wrapped_knob_grid(commands, body);
        for (param_name, label) in OP_PARAM_NAMES[op_idx].iter().zip(OP_SHORT_LABELS.iter()) {
            spawn_param_with_label(commands, grid, params, param_name, Some(label));
        }
    }

    // Mod & Performance tab
    let mod_body = spawn_tab_body_container(commands, root, FmPanelTab::Mod, false);
    for name in MOD_TAB_ENUM_PARAMS {
        spawn_param_with_label(commands, mod_body, params, name, None);
    }
    let mod_grid = spawn_wrapped_knob_grid(commands, mod_body);
    let mod_labels = [
        "Res", "Spread", "Glide", "Pitch", "Mod Env", "Cross", "LFO Hz", "LFO Amt",
    ];
    for (name, label) in MOD_TAB_KNOB_PARAMS.iter().zip(mod_labels.iter()) {
        spawn_param_with_label(commands, mod_grid, params, name, Some(label));
    }
    let toggle_row = spawn_compact_toggle_row(commands, mod_body);
    for name in MOD_TAB_TOGGLE_PARAMS {
        spawn_param_with_label(commands, toggle_row, params, name, Some("Sync"));
    }

    // Advanced 4x4 Matrix & manual carrier overrides tab
    let matrix_body = spawn_tab_body_container(commands, root, FmPanelTab::Matrix, false);
    let carrier_row = spawn_compact_toggle_row(commands, matrix_body);
    let carrier_labels = ["Car 1", "Car 2", "Car 3", "Car 4"];
    for (name, label) in MATRIX_CARRIER_PARAMS.iter().zip(carrier_labels.iter()) {
        spawn_param_with_label(commands, carrier_row, params, name, Some(label));
    }
    let matrix_grid = spawn_wrapped_knob_grid(commands, matrix_body);
    for row in 0..FM_OPERATOR_COUNT {
        for col in 0..FM_OPERATOR_COUNT {
            let param_name = format!("m{row}_{col}");
            let label = format!("{}->{}", col + 1, row + 1);
            spawn_param_with_label(commands, matrix_grid, params, &param_name, Some(&label));
        }
    }
}

fn spawn_tab_body_container(
    commands: &mut Commands,
    root: Entity,
    tab: FmPanelTab,
    visible: bool,
) -> Entity {
    let ent = commands
        .spawn((
            FmTabContent { tab },
            Node {
                display: if visible {
                    Display::Flex
                } else {
                    Display::None
                },
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(6.0),
                width: Val::Percent(100.0),
                padding: UiRect::vertical(Val::Px(3.0)),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .id();
    commands.entity(root).add_child(ent);
    ent
}

fn spawn_wrapped_knob_grid(commands: &mut Commands, parent: Entity) -> Entity {
    let ent = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::FlexStart,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(KNOB_GRID_COLUMN_GAP_PX),
                row_gap: Val::Px(KNOB_GRID_ROW_GAP_PX),
                width: Val::Percent(100.0),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .id();
    commands.entity(parent).add_child(ent);
    ent
}

fn spawn_compact_toggle_row(commands: &mut Commands, parent: Entity) -> Entity {
    let ent = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(6.0),
                row_gap: Val::Px(4.0),
                width: Val::Percent(100.0),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .id();
    commands.entity(parent).add_child(ent);
    ent
}
