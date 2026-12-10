//! Redesigned, low-clutter FM Synthesizer UI panel for `TonaRack`.
//!
//! Replaces the flat 54-knob auto-generated dump on `FM` nodes with:
//! - Categorized, brand-free factory preset browser (`All`, `Pad`, `Pluck`, `Stab`, `Melody`,
//!   `Keys`, `Bass`, `Bell`, `Brass`) + `Prev`/`Next` stepping and momentary chord audition.
//! - Compact OLED-style 4-operator algorithm selector (`1..=8`) with live routing diagram and
//!   per-operator Carrier (`C`) / Modulator (`M`) role badges.
//! - Always-visible 4-knob core macro strip (`FM Depth`, `Feedback`, `Cutoff`, `Gain`).
//! - Clean tabbed detail section (`OP1`..`OP4`, `Mod`, `Matrix`) keeping only 6 operator knobs
//!   visible at a time while preserving full access to LFO, performance, and the 4x4 matrix.

use audio_engine::{
    events::{MidiEvent, TimedMidiEvent},
    modules::fm::{FM_CARRIERS, FM_FACTORY_PRESETS, FmAlgorithm, FmPresetCategory},
};
use bevy::prelude::*;
use vut::Interaction;

use crate::{
    audio::{
        backend::{AudioBackend, AudioCommand},
        graph::NodeId,
    },
    core::events::AppEvent,
    ui::{
        theme::{Theme, ThemePalette, WorkspaceThemeMode},
        widgets::{find_node_id, knob::Knob, radio_group::RadioGroup, toggle::Toggle},
    },
};

mod spawn;
pub use spawn::build_fm_synth_ui;

/// Number of FM operators in [`audio_engine::modules::fm::FmSynthNode`].
pub const FM_OPERATOR_COUNT: usize = 4;
/// Number of built-in FM algorithms (`0..=7`).
pub const FM_ALGORITHM_COUNT: usize = 8;

/// Active detail tab inside an FM synth module card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum FmPanelTab {
    /// Operator 1 (`Ratio`, `Level`, `Attack`, `Decay`, `Sustain`, `Release`).
    #[default]
    Op1 = 0,
    /// Operator 2 (`Ratio`, `Level`, `Attack`, `Decay`, `Sustain`, `Release`).
    Op2 = 1,
    /// Operator 3 (`Ratio`, `Level`, `Attack`, `Decay`, `Sustain`, `Release`).
    Op3 = 2,
    /// Operator 4 (`Ratio`, `Level`, `Attack`, `Decay`, `Sustain`, `Release`).
    Op4 = 3,
    /// Modulation & performance (`Resonance`, `Spread`, `Glide`, `Pitch`, `Mod Env`, `Cross Mod`, LFO).
    Mod = 4,
    /// Advanced 4x4 modulation matrix and manual carrier overrides.
    Matrix = 5,
}

impl FmPanelTab {
    /// All tabs in display order.
    pub const ALL: [Self; 6] = [
        Self::Op1,
        Self::Op2,
        Self::Op3,
        Self::Op4,
        Self::Mod,
        Self::Matrix,
    ];

    /// Short tab button label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Op1 => "OP1",
            Self::Op2 => "OP2",
            Self::Op3 => "OP3",
            Self::Op4 => "OP4",
            Self::Mod => "Mod",
            Self::Matrix => "Matrix",
        }
    }
}

const FM_ALGO_TOPOLOGY_LABELS: [&str; FM_ALGORITHM_COUNT] = [
    "4 -> 3 -> 2 -> 1",
    "(4 + 3) -> 2 -> 1",
    "4 -> (3 + 2) -> 1",
    "(4 -> 3) + (2 -> 1)",
    "(4 -> 3 -> 2) + 1",
    "(4 -> 3) + 2 + 1",
    "1 + 2 + 3 + 4",
    "4 -> (1 + 2 + 3)",
];

const FM_ALGO_NAMES: [&str; FM_ALGORITHM_COUNT] = [
    "Cascade",
    "Bell",
    "Split",
    "Dual Pair",
    "Stack + Sub",
    "Pair + 2",
    "Additive",
    "Fanout",
];

/// Short routing topology caption for each 4-operator FM algorithm (`0..=7`).
#[must_use]
pub const fn fm_algo_topology_label(algo_idx: usize) -> &'static str {
    if algo_idx < FM_ALGO_TOPOLOGY_LABELS.len() {
        FM_ALGO_TOPOLOGY_LABELS[algo_idx]
    } else {
        FM_ALGO_TOPOLOGY_LABELS[0]
    }
}

/// Short musical role label for each 4-operator FM algorithm (`0..=7`).
#[must_use]
pub const fn fm_algo_name(algo_idx: usize) -> &'static str {
    if algo_idx < FM_ALGO_NAMES.len() {
        FM_ALGO_NAMES[algo_idx]
    } else {
        FM_ALGO_NAMES[0]
    }
}

/// Per-node UI state for the redesigned FM synth panel.
#[derive(Component, Debug, Clone, Copy)]
pub struct FmPanelState {
    /// Selected index into [`FM_FACTORY_PRESETS`], or `None` when on default init state.
    pub active_preset_idx: Option<usize>,
    /// Active category filter (`None` = All categories).
    pub active_category: Option<FmPresetCategory>,
    /// Currently visible detail tab (`Op1..Op4`, `Mod`, `Matrix`).
    pub active_tab: FmPanelTab,
    /// Whether the inline preset picker list is currently expanded.
    pub preset_list_open: bool,
    /// Cached algorithm index (`0..=7`) for diagram and carrier badge display.
    pub algo_idx: u8,
}

impl Default for FmPanelState {
    fn default() -> Self {
        Self {
            active_preset_idx: None,
            active_category: None,
            active_tab: FmPanelTab::Op1,
            preset_list_open: false,
            algo_idx: FmAlgorithm::Cascade as u8,
        }
    }
}

/// Category filter chip in the FM preset header.
#[derive(Component, Debug, Clone, Copy)]
pub struct FmCategoryChip {
    pub category: Option<FmPresetCategory>,
}

/// Preset navigation / menu toggle button in the FM header.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum FmPresetActionButton {
    Prev,
    Next,
    ToggleList,
}

/// Selectable row inside the collapsible FM preset picker list.
#[derive(Component, Debug, Clone, Copy)]
pub struct FmPresetRowButton {
    pub preset_idx: usize,
}

/// Marker on the collapsible preset list container.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct FmPresetListContainer;

/// Marker on the active preset title text in the FM header bar.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct FmPresetTitleText;

/// Marker on the active preset description text beneath the header bar.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct FmPresetDescText;

/// Marker on the OLED topology caption text (e.g. `Dual Pair · (4 -> 3) + (2 -> 1)`).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct FmAlgoCaptionText;

/// One of the 8 compact algorithm selector buttons (`1..=8`).
#[derive(Component, Debug, Clone, Copy)]
pub struct FmAlgoButton {
    pub algo_idx: u8,
}

/// Operator role badge (`C` = Carrier, `M` = Modulator) on the `OP1..OP4` tab buttons.
#[derive(Component, Debug, Clone, Copy)]
pub struct FmOpRoleBadgeText {
    pub op_index: usize,
}

/// Detail tab button (`OP1`..`OP4`, `Mod`, `Matrix`).
#[derive(Component, Debug, Clone, Copy)]
pub struct FmTabButton {
    pub tab: FmPanelTab,
}

/// Detail tab content container toggled via `Node::display`.
#[derive(Component, Debug, Clone, Copy)]
pub struct FmTabContent {
    pub tab: FmPanelTab,
}

/// Momentary audition chord trigger inside the FM preset header.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct FmAuditionButton {
    pub is_playing: bool,
}

pub(super) const ACCENT_ACTIVE_BG: Color = Color::srgb(0.76, 0.48, 0.14);
pub(super) const ACCENT_ACTIVE_TEXT: Color = Color::WHITE;
pub(super) const CARRIER_BADGE_COLOR: Color = Color::srgb(0.95, 0.68, 0.24);
pub(super) const MODULATOR_BADGE_COLOR: Color = Color::srgb(0.45, 0.68, 0.86);
pub(super) const OLED_TEXT_PRIMARY: Color = Color::srgb(0.93, 0.94, 0.96);
pub(super) const OLED_TEXT_MUTED: Color = Color::srgb(0.62, 0.66, 0.74);

const AUDITION_NOTES: [u8; 3] = [60, 64, 67];
const AUDITION_VELOCITY: f32 = 0.72;

/// Bevy plugin registering all interactive systems for the redesigned FM synth panel.
#[derive(Debug, Default)]
pub struct FmPanelPlugin;

impl Plugin for FmPanelPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                (
                    handle_fm_category_buttons,
                    handle_fm_preset_interactions,
                    handle_fm_algo_buttons,
                    handle_fm_tab_buttons,
                    handle_fm_audition_button,
                ),
                sync_fm_panel_visuals,
            )
                .chain(),
        );
    }
}

fn resolve_palette(mode: Option<&WorkspaceThemeMode>) -> ThemePalette {
    match mode {
        Some(active) => active.palette(),
        None => WorkspaceThemeMode::default().palette(),
    }
}

fn filtered_preset_indices(category: Option<FmPresetCategory>) -> Vec<usize> {
    FM_FACTORY_PRESETS
        .iter()
        .enumerate()
        .filter(|(_, p)| category.is_none_or(|c| p.category == c))
        .map(|(i, _)| i)
        .collect()
}

struct PresetApplyTarget<'a> {
    node_id: NodeId,
    preset_idx: usize,
    panel: &'a mut FmPanelState,
}

fn apply_preset_index(
    target: PresetApplyTarget<'_>,
    knobs_q: &mut Query<(
        Entity,
        &mut Knob,
        Option<&mut vut::widgets::encoder::EncoderState>,
    )>,
    radios_q: &mut Query<(Entity, &mut RadioGroup)>,
    toggles_q: &mut Query<(Entity, &mut Toggle)>,
    node_id_q: &Query<&NodeId>,
    parent_q: &Query<&ChildOf>,
    app_events: &mut MessageWriter<AppEvent>,
) {
    let PresetApplyTarget {
        node_id: target_node_id,
        preset_idx,
        panel,
    } = target;
    let Some(preset) = FM_FACTORY_PRESETS.get(preset_idx) else {
        return;
    };
    let params = preset.parameter_values();
    panel.active_preset_idx = Some(preset_idx);
    panel.algo_idx = preset.algo as u8;

    for (knob_ent, mut knob, enc_opt) in knobs_q.iter_mut() {
        if find_node_id(knob_ent, node_id_q, parent_q) == Some(target_node_id)
            && let Some(&(_, raw_val)) = params.iter().find(|(n, _)| *n == knob.param_name)
        {
            let clamped = raw_val.clamp(knob.min, knob.max);
            knob.value = clamped;
            knob.effective_value = clamped;
            if let Some(mut enc) = enc_opt {
                enc.current = clamped;
            }
        }
    }

    for (radio_ent, mut radio) in radios_q.iter_mut() {
        if find_node_id(radio_ent, node_id_q, parent_q) == Some(target_node_id)
            && let Some(&(_, raw_val)) = params.iter().find(|(n, _)| *n == radio.param_name)
        {
            radio.selected_index =
                (raw_val.round() as usize).min(radio.options.len().saturating_sub(1));
        }
    }

    for (toggle_ent, mut toggle) in toggles_q.iter_mut() {
        if find_node_id(toggle_ent, node_id_q, parent_q) == Some(target_node_id)
            && let Some(&(_, raw_val)) = params.iter().find(|(n, _)| *n == toggle.param_name)
        {
            toggle.value = raw_val >= 0.5;
        }
    }

    for (param_name, val) in params {
        app_events.write(AppEvent::ParameterChange {
            node_id: target_node_id.0,
            param_name: param_name.to_string(),
            value: val,
        });
    }
}

/// Handles clicks on the FM preset category filter chips (`All`, `Pad`, `Pluck`, `Stab`, etc.).
pub fn handle_fm_category_buttons(
    changed_q: Query<(Entity, &Interaction, &FmCategoryChip), Changed<Interaction>>,
    mut panels_q: Query<(Entity, &mut FmPanelState)>,
    node_id_q: Query<&NodeId>,
    parent_q: Query<&ChildOf>,
) {
    for (btn_ent, inter, chip) in &changed_q {
        if *inter != Interaction::Pressed {
            continue;
        }
        let Some(nid) = find_node_id(btn_ent, &node_id_q, &parent_q) else {
            continue;
        };
        for (panel_ent, mut panel) in &mut panels_q {
            if find_node_id(panel_ent, &node_id_q, &parent_q) == Some(nid) {
                panel.active_category = chip.category;
                panel.preset_list_open = true;
            }
        }
    }
}

type FmPresetActionQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction, &'static FmPresetActionButton),
    Changed<Interaction>,
>;

type FmPresetRowQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static Interaction, &'static FmPresetRowButton), Changed<Interaction>>;

type FmControlQueries<'w, 's> = (
    Query<
        'w,
        's,
        (
            Entity,
            &'static mut Knob,
            Option<&'static mut vut::widgets::encoder::EncoderState>,
        ),
    >,
    Query<'w, 's, (Entity, &'static mut RadioGroup)>,
    Query<'w, 's, (Entity, &'static mut Toggle)>,
);

/// Handles `Prev`, `Next`, dropdown toggle, and preset row clicks on FM synth nodes.
pub fn handle_fm_preset_interactions(
    action_q: FmPresetActionQuery,
    row_q: FmPresetRowQuery,
    mut panels_q: Query<(Entity, &mut FmPanelState)>,
    (mut knobs_q, mut radios_q, mut toggles_q): FmControlQueries,
    (node_id_q, parent_q): (Query<&NodeId>, Query<&ChildOf>),
    mut app_events: MessageWriter<AppEvent>,
) {
    let mut actions: Vec<(NodeId, FmPresetActionButton)> = Vec::new();
    for (ent, inter, action) in &action_q {
        if *inter == Interaction::Pressed
            && let Some(nid) = find_node_id(ent, &node_id_q, &parent_q)
        {
            actions.push((nid, *action));
        }
    }
    let mut selected_rows: Vec<(NodeId, usize)> = Vec::new();
    for (ent, inter, row) in &row_q {
        if *inter == Interaction::Pressed
            && let Some(nid) = find_node_id(ent, &node_id_q, &parent_q)
        {
            selected_rows.push((nid, row.preset_idx));
        }
    }
    if actions.is_empty() && selected_rows.is_empty() {
        return;
    }

    for (nid, action) in actions {
        for (panel_ent, mut panel) in &mut panels_q {
            if find_node_id(panel_ent, &node_id_q, &parent_q) != Some(nid) {
                continue;
            }
            match action {
                FmPresetActionButton::ToggleList => {
                    panel.preset_list_open = !panel.preset_list_open;
                }
                FmPresetActionButton::Prev | FmPresetActionButton::Next => {
                    let indices = filtered_preset_indices(panel.active_category);
                    if indices.is_empty() {
                        continue;
                    }
                    let cur_pos = panel
                        .active_preset_idx
                        .and_then(|idx| indices.iter().position(|&i| i == idx));
                    let step_forward = matches!(action, FmPresetActionButton::Next);
                    let next_pos = match (step_forward, cur_pos) {
                        (true, Some(pos)) => (pos + 1) % indices.len(),
                        (true, None) => 0,
                        (false, Some(pos)) => (pos + indices.len() - 1) % indices.len(),
                        (false, None) => indices.len() - 1,
                    };
                    apply_preset_index(
                        PresetApplyTarget {
                            node_id: nid,
                            preset_idx: indices[next_pos],
                            panel: &mut panel,
                        },
                        &mut knobs_q,
                        &mut radios_q,
                        &mut toggles_q,
                        &node_id_q,
                        &parent_q,
                        &mut app_events,
                    );
                }
            }
        }
    }

    for (nid, preset_idx) in selected_rows {
        for (panel_ent, mut panel) in &mut panels_q {
            if find_node_id(panel_ent, &node_id_q, &parent_q) != Some(nid) {
                continue;
            }
            panel.preset_list_open = false;
            apply_preset_index(
                PresetApplyTarget {
                    node_id: nid,
                    preset_idx,
                    panel: &mut panel,
                },
                &mut knobs_q,
                &mut radios_q,
                &mut toggles_q,
                &node_id_q,
                &parent_q,
                &mut app_events,
            );
        }
    }
}

/// Handles clicks on the 8 compact FM routing algorithm selector buttons (`1..=8`).
pub fn handle_fm_algo_buttons(
    changed_q: Query<(Entity, &Interaction, &FmAlgoButton), Changed<Interaction>>,
    mut panels_q: Query<(Entity, &mut FmPanelState)>,
    (node_id_q, parent_q): (Query<&NodeId>, Query<&ChildOf>),
    mut app_events: MessageWriter<AppEvent>,
) {
    for (btn_ent, inter, btn) in &changed_q {
        if *inter != Interaction::Pressed {
            continue;
        }
        let Some(nid) = find_node_id(btn_ent, &node_id_q, &parent_q) else {
            continue;
        };
        for (panel_ent, mut panel) in &mut panels_q {
            if find_node_id(panel_ent, &node_id_q, &parent_q) == Some(nid) {
                panel.algo_idx = btn.algo_idx.min((FM_ALGORITHM_COUNT - 1) as u8);
            }
        }
        app_events.write(AppEvent::ParameterChange {
            node_id: nid.0,
            param_name: String::from("algo"),
            value: f32::from(btn.algo_idx),
        });
    }
}

/// Handles switching between `OP1`, `OP2`, `OP3`, `OP4`, `Mod`, and `Matrix` detail tabs.
pub fn handle_fm_tab_buttons(
    changed_q: Query<(Entity, &Interaction, &FmTabButton), Changed<Interaction>>,
    mut panels_q: Query<(Entity, &mut FmPanelState)>,
    node_id_q: Query<&NodeId>,
    parent_q: Query<&ChildOf>,
) {
    for (btn_ent, inter, btn) in &changed_q {
        if *inter != Interaction::Pressed {
            continue;
        }
        let Some(nid) = find_node_id(btn_ent, &node_id_q, &parent_q) else {
            continue;
        };
        for (panel_ent, mut panel) in &mut panels_q {
            if find_node_id(panel_ent, &node_id_q, &parent_q) == Some(nid) {
                panel.active_tab = btn.tab;
            }
        }
    }
}

/// Handles momentary chord auditioning on an FM synth node.
pub fn handle_fm_audition_button(
    mut btn_q: Query<(Entity, &Interaction, &mut FmAuditionButton), Changed<Interaction>>,
    node_id_q: Query<&NodeId>,
    parent_q: Query<&ChildOf>,
    backend: Option<Res<AudioBackend>>,
) {
    for (ent, inter, mut btn) in &mut btn_q {
        let should_play = *inter == Interaction::Pressed;
        if should_play == btn.is_playing {
            continue;
        }
        btn.is_playing = should_play;
        let Some(nid) = find_node_id(ent, &node_id_q, &parent_q) else {
            continue;
        };
        if let Some(be) = backend.as_deref() {
            let events: Vec<TimedMidiEvent> = AUDITION_NOTES
                .into_iter()
                .map(|note| TimedMidiEvent {
                    timing: 0,
                    event: if should_play {
                        MidiEvent::NoteOn {
                            channel: 0,
                            note,
                            velocity: AUDITION_VELOCITY,
                        }
                    } else {
                        MidiEvent::NoteOff {
                            channel: 0,
                            note,
                            velocity: 0.0,
                        }
                    },
                })
                .collect();
            if let Err(err) = be.command_sender.send(AudioCommand::SendNodeMessage(
                nid.into(),
                audio_engine::graph::GraphMessage::MidiEvent(events),
            )) {
                warn!("Failed to send FM audition MIDI to {nid:?}: {err:?}");
            }
        }
    }
}

type FmVisualTextQueries<'w, 's> = (
    Query<'w, 's, (Entity, &'static mut Text), With<FmPresetTitleText>>,
    Query<
        'w,
        's,
        (Entity, &'static mut Text),
        (With<FmPresetDescText>, Without<FmPresetTitleText>),
    >,
    Query<
        'w,
        's,
        (Entity, &'static mut Text),
        (
            With<FmAlgoCaptionText>,
            Without<FmPresetTitleText>,
            Without<FmPresetDescText>,
        ),
    >,
    Query<
        'w,
        's,
        (
            Entity,
            &'static FmOpRoleBadgeText,
            &'static mut Text,
            &'static mut TextColor,
        ),
        (
            Without<FmPresetTitleText>,
            Without<FmPresetDescText>,
            Without<FmAlgoCaptionText>,
        ),
    >,
);

type FmVisualStyleQueries<'w, 's> = (
    Query<
        'w,
        's,
        (
            Entity,
            &'static FmCategoryChip,
            &'static mut BackgroundColor,
            &'static Children,
        ),
    >,
    Query<
        'w,
        's,
        (
            Entity,
            &'static FmAlgoButton,
            &'static mut BackgroundColor,
            &'static Children,
        ),
        Without<FmCategoryChip>,
    >,
    Query<
        'w,
        's,
        (
            Entity,
            &'static FmTabButton,
            &'static mut BackgroundColor,
            &'static Children,
        ),
        (Without<FmCategoryChip>, Without<FmAlgoButton>),
    >,
    Query<'w, 's, (Entity, &'static FmTabContent, &'static mut Node)>,
    Query<
        'w,
        's,
        (Entity, &'static mut Node),
        (With<FmPresetListContainer>, Without<FmTabContent>),
    >,
    Query<
        'w,
        's,
        (
            Entity,
            &'static FmPresetRowButton,
            &'static mut Node,
            &'static mut BackgroundColor,
        ),
        (
            Without<FmTabContent>,
            Without<FmPresetListContainer>,
            Without<FmCategoryChip>,
            Without<FmAlgoButton>,
            Without<FmTabButton>,
        ),
    >,
);

/// Keeps all FM panel labels, active chips, algorithm highlights, operator role badges,
/// collapsible preset picker rows, and tab visibility synchronized with [`FmPanelState`].
pub fn sync_fm_panel_visuals(
    panels_q: Query<(Entity, &FmPanelState), Changed<FmPanelState>>,
    (mut title_q, mut desc_q, mut caption_q, mut role_q): FmVisualTextQueries,
    (mut cat_q, mut algo_q, mut tab_btn_q, mut tab_body_q, mut list_q, mut row_q): FmVisualStyleQueries,
    mut text_color_q: Query<&mut TextColor, Without<FmOpRoleBadgeText>>,
    (node_id_q, parent_q): (Query<&NodeId>, Query<&ChildOf>),
    theme_mode: Option<Res<WorkspaceThemeMode>>,
) {
    if panels_q.is_empty() {
        return;
    }
    let palette = resolve_palette(theme_mode.as_deref());
    let idle_chip_bg = palette.chassis_keycap;
    let idle_chip_text = palette.ink_primary;
    let algo_idle_bg = Color::srgba(1.0, 1.0, 1.0, 0.08);

    for (panel_ent, panel) in &panels_q {
        let Some(nid) = find_node_id(panel_ent, &node_id_q, &parent_q) else {
            continue;
        };
        let active_preset = panel
            .active_preset_idx
            .and_then(|i| FM_FACTORY_PRESETS.get(i));
        let title_str = active_preset.map_or_else(
            || String::from("Init 4-Op Patch"),
            |p| format!("{} · {}", p.name, p.category.label()),
        );
        let desc_str = active_preset.map_or_else(
            || String::from("Select a preset or pick an algorithm below"),
            |p| String::from(p.description),
        );
        let algo_usize = usize::from(panel.algo_idx).min(FM_ALGORITHM_COUNT - 1);
        let caption_str = format!(
            "ALG {} · {}  ({})",
            algo_usize + 1,
            fm_algo_name(algo_usize),
            fm_algo_topology_label(algo_usize)
        );
        let carriers = FM_CARRIERS[algo_usize];

        for (ent, mut text) in &mut title_q {
            if find_node_id(ent, &node_id_q, &parent_q) == Some(nid) {
                text.0.clone_from(&title_str);
            }
        }
        for (ent, mut text) in &mut desc_q {
            if find_node_id(ent, &node_id_q, &parent_q) == Some(nid) {
                text.0.clone_from(&desc_str);
            }
        }
        for (ent, mut text) in &mut caption_q {
            if find_node_id(ent, &node_id_q, &parent_q) == Some(nid) {
                text.0.clone_from(&caption_str);
            }
        }
        for (ent, badge, mut text, mut color) in &mut role_q {
            if find_node_id(ent, &node_id_q, &parent_q) == Some(nid) {
                let Some(&is_carrier) = carriers.get(badge.op_index) else {
                    warn!(
                        op_index = badge.op_index,
                        algo = algo_usize,
                        "FM role badge references out-of-range operator index"
                    );
                    continue;
                };
                text.0 = if is_carrier {
                    String::from("C")
                } else {
                    String::from("M")
                };
                color.0 = if is_carrier {
                    CARRIER_BADGE_COLOR
                } else {
                    MODULATOR_BADGE_COLOR
                };
            }
        }
        for (ent, chip, mut bg, children) in &mut cat_q {
            if find_node_id(ent, &node_id_q, &parent_q) == Some(nid) {
                let active = chip.category == panel.active_category;
                bg.0 = if active {
                    ACCENT_ACTIVE_BG
                } else {
                    idle_chip_bg
                };
                let tc = if active {
                    ACCENT_ACTIVE_TEXT
                } else {
                    idle_chip_text
                };
                for &c in children {
                    if let Ok(mut col) = text_color_q.get_mut(c) {
                        col.0 = tc;
                    }
                }
            }
        }
        for (ent, btn, mut bg, children) in &mut algo_q {
            if find_node_id(ent, &node_id_q, &parent_q) == Some(nid) {
                let active = btn.algo_idx == panel.algo_idx;
                bg.0 = if active {
                    ACCENT_ACTIVE_BG
                } else {
                    algo_idle_bg
                };
                let tc = if active {
                    ACCENT_ACTIVE_TEXT
                } else {
                    OLED_TEXT_PRIMARY
                };
                for &c in children {
                    if let Ok(mut col) = text_color_q.get_mut(c) {
                        col.0 = tc;
                    }
                }
            }
        }
        for (ent, btn, mut bg, children) in &mut tab_btn_q {
            if find_node_id(ent, &node_id_q, &parent_q) == Some(nid) {
                let active = btn.tab == panel.active_tab;
                bg.0 = if active {
                    Theme::CHASSIS_KEYCAP_ACTIVE
                } else {
                    idle_chip_bg
                };
                let tc = if active {
                    ACCENT_ACTIVE_TEXT
                } else {
                    idle_chip_text
                };
                for &c in children {
                    if let Ok(mut col) = text_color_q.get_mut(c) {
                        col.0 = tc;
                    }
                }
            }
        }
        for (ent, body, mut node) in &mut tab_body_q {
            if find_node_id(ent, &node_id_q, &parent_q) == Some(nid) {
                node.display = if body.tab == panel.active_tab {
                    Display::Flex
                } else {
                    Display::None
                };
            }
        }
        for (ent, mut node) in &mut list_q {
            if find_node_id(ent, &node_id_q, &parent_q) == Some(nid) {
                node.display = if panel.preset_list_open {
                    Display::Flex
                } else {
                    Display::None
                };
            }
        }
        for (ent, row, mut node, mut bg) in &mut row_q {
            if find_node_id(ent, &node_id_q, &parent_q) == Some(nid) {
                let Some(preset) = FM_FACTORY_PRESETS.get(row.preset_idx) else {
                    continue;
                };
                let matches_cat = panel.active_category.is_none_or(|c| preset.category == c);
                node.display = if matches_cat {
                    Display::Flex
                } else {
                    Display::None
                };
                let is_active = panel.active_preset_idx == Some(row.preset_idx);
                bg.0 = if is_active {
                    ACCENT_ACTIVE_BG
                } else {
                    Color::srgba(1.0, 1.0, 1.0, 0.05)
                };
            }
        }
    }
}
