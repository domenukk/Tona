//! Reactive transport HUD, top-bar toggle visuals, and Edit menu enabled-state syncing.

use bevy::prelude::*;
use vut::Interaction;

use super::{
    BpmDirectEditState, BpmDisplay, CABLE_MINIMAL_ACTIVE_BG, CABLE_MINIMAL_HOVER_BG,
    CABLE_MINIMAL_ICON, CableModeButton, ClearButtonText, ClearConfirmState, EditMenuItemKind,
    EditMenuItemLabel, EditMenuItemShortcut, KEYBOARD_ACTIVE_BG, KEYBOARD_ACTIVE_HOVER_BG,
    KEYBOARD_ACTIVE_ICON_DARK, KEYBOARD_ACTIVE_ICON_LIGHT, LOOP_ACTIVE_BG, LOOP_ACTIVE_HOVER_BG,
    LOOP_ACTIVE_ICON, PLAY_ACTIVE_BG, PLAY_ACTIVE_HOVER_BG, PLAY_ACTIVE_ICON, SelectToolButton,
    TopPanelHoverButton, TopPanelMenuEntry, TransportLoopBeatText, TransportLoopButton,
    TransportLoopIcon, TransportPlayPauseButton, TransportPlayPauseIcon,
};
use crate::{
    audio::{graph::NodeId, music::Transport},
    core::state::TonaRackState,
    ui::{
        theme::{CableViewMode, CanvasToolMode, Theme, ThemePalette, WorkspaceThemeMode},
        widgets::{
            Selected,
            node::NodeViewport,
            svg_icons::{SvgIcon, SvgIconKind},
        },
    },
};

/// Minimum BPM change that triggers a `BpmDisplay` text format update.
const BPM_DISPLAY_UPDATE_EPS: f32 = 0.05;
/// Default beats per bar when `time_sig_map` is empty.
const DEFAULT_BEATS_PER_BAR: u32 = 4;
/// Default cycle bars displayed on `TransportLoopBeatText` when `loop_enabled` is false.
const DEFAULT_CYCLE_BARS: u32 = 4;

/// Cached visual snapshot preventing per-frame allocations in [`sync_top_panel_transport_hud`].
#[derive(Debug, Default)]
pub struct TransportHudSnapshot {
    initialized: bool,
    last_playing: bool,
    last_loop_enabled: bool,
    last_dark: bool,
    last_bar: u32,
    last_beat: u32,
    last_shown_bpm: f32,
    fmt_buf: String,
}

type PlayPauseBtnVisualQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (With<TransportPlayPauseButton>, Without<TransportLoopButton>),
>;
type LoopBtnVisualQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (With<TransportLoopButton>, Without<TransportPlayPauseButton>),
>;
type PlayPauseIconQuery<'w, 's> =
    Query<'w, 's, &'static mut SvgIcon, (With<TransportPlayPauseIcon>, Without<TransportLoopIcon>)>;
type LoopIconQuery<'w, 's> =
    Query<'w, 's, &'static mut SvgIcon, (With<TransportLoopIcon>, Without<TransportPlayPauseIcon>)>;
type LoopBeatTextQuery<'w, 's> =
    Query<'w, 's, &'static mut Text, (With<TransportLoopBeatText>, Without<BpmDisplay>)>;
type BpmTextSyncQuery<'w, 's> =
    Query<'w, 's, &'static mut Text, (With<BpmDisplay>, Without<TransportLoopBeatText>)>;

/// Computes the 1-based `(bar, beat)` display coordinates (`1.1`..`4.4` in 4/4, `1.1`..`4.7` in 7/8).
#[must_use]
fn compute_loop_bar_beat(transport: &Transport) -> (u32, u32) {
    const QUARTER_NOTE_DENOM: f64 = 4.0;
    let (pulses_per_bar, denom) = transport
        .time_sig_map
        .iter()
        .rfind(|(pos, _, _)| *pos <= transport.position_beats.max(0.0))
        .map_or(
            (DEFAULT_BEATS_PER_BAR, DEFAULT_BEATS_PER_BAR),
            |(_, num, den)| (u32::from((*num).max(1)), u32::from((*den).max(1))),
        );
    let quarter_beats_per_pulse = QUARTER_NOTE_DENOM / f64::from(denom);
    let bar_len_beats = (f64::from(pulses_per_bar) * quarter_beats_per_pulse).max(0.25);

    let rel_beats = if transport.loop_enabled && transport.loop_end > transport.loop_start {
        let span = (transport.loop_end - transport.loop_start).max(0.25);
        (transport.position_beats - transport.loop_start).rem_euclid(span)
    } else {
        let cycle_beats = bar_len_beats * f64::from(DEFAULT_CYCLE_BARS);
        transport.position_beats.max(0.0).rem_euclid(cycle_beats)
    };

    let bar_idx = ((rel_beats / bar_len_beats).floor() as u32).min(98) + 1;
    let pulse_idx = ((rel_beats.rem_euclid(bar_len_beats) / quarter_beats_per_pulse).floor()
        as u32)
        .min(pulses_per_bar - 1)
        + 1;
    (bar_idx, pulse_idx)
}

type TransportHoverChangedQuery<'w, 's> = Query<
    'w,
    's,
    (),
    (
        Changed<Interaction>,
        Or<(With<TransportPlayPauseButton>, With<TransportLoopButton>)>,
    ),
>;

type TransportHudRes<'w> = (
    Option<Res<'w, Transport>>,
    Option<Res<'w, WorkspaceThemeMode>>,
    Option<Res<'w, BpmDirectEditState>>,
);

/// Synchronizes `Play/Pause`, `Loop`, `Bar.Beat`, and `BpmDisplay` widgets from [`Transport`]
/// with zero heap allocations whenever displayed values are unchanged.
pub fn sync_top_panel_transport_hud(
    (transport, theme_mode, bpm_edit): TransportHudRes,
    mut play_btn_q: PlayPauseBtnVisualQuery,
    mut loop_btn_q: LoopBtnVisualQuery,
    (mut play_icon_q, mut loop_icon_q): (PlayPauseIconQuery, LoopIconQuery),
    (mut beat_txt_q, mut bpm_txt_q): (LoopBeatTextQuery, BpmTextSyncQuery),
    hover_changed_q: TransportHoverChangedQuery,
    mut snap: Local<TransportHudSnapshot>,
) {
    let Some(transport) = transport else {
        return;
    };
    let mode = WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let palette = mode.palette();
    let theme_changed = snap.last_dark != mode.is_dark();
    let transport_changed = transport.is_changed();
    if snap.initialized && !transport_changed && !theme_changed && hover_changed_q.is_empty() {
        return;
    }

    let is_playing = transport.is_playing;
    let loop_enabled = transport.loop_enabled;

    // Button background fills (reactive to playing/loop state + theme + hover)
    for (inter, mut bg) in &mut play_btn_q {
        let hovered = matches!(*inter, Interaction::Hovered | Interaction::Pressed);
        let target = match (is_playing, hovered) {
            (true, true) => PLAY_ACTIVE_HOVER_BG,
            (true, false) => PLAY_ACTIVE_BG,
            (false, true) => palette.chassis_keycap_hover,
            (false, false) => palette.chassis_keycap,
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }
    for (inter, mut bg) in &mut loop_btn_q {
        let hovered = matches!(*inter, Interaction::Hovered | Interaction::Pressed);
        let target = match (loop_enabled, hovered) {
            (true, true) => LOOP_ACTIVE_HOVER_BG,
            (true, false) => LOOP_ACTIVE_BG,
            (false, true) => palette.chassis_keycap_hover,
            (false, false) => palette.chassis_keycap,
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }

    if !snap.initialized || snap.last_playing != is_playing || theme_changed {
        let target_kind = if is_playing {
            SvgIconKind::PauseBars
        } else {
            SvgIconKind::PlayTriangle
        };
        let target_color = if is_playing {
            PLAY_ACTIVE_ICON
        } else {
            palette.ink_primary
        };
        for mut icon in &mut play_icon_q {
            if icon.kind != target_kind || icon.color != target_color {
                icon.kind = target_kind;
                icon.color = target_color;
            }
        }
        snap.last_playing = is_playing;
    }

    if !snap.initialized || snap.last_loop_enabled != loop_enabled || theme_changed {
        let target_color = if loop_enabled {
            LOOP_ACTIVE_ICON
        } else {
            palette.ink_primary
        };
        for mut icon in &mut loop_icon_q {
            if icon.color != target_color {
                icon.color = target_color;
            }
        }
        snap.last_loop_enabled = loop_enabled;
    }
    snap.last_dark = mode.is_dark();

    let (bar, beat) = compute_loop_bar_beat(&transport);
    if !snap.initialized || bar != snap.last_bar || beat != snap.last_beat {
        use std::fmt::Write as _;
        snap.fmt_buf.clear();
        if let Err(err) = write!(snap.fmt_buf, "{bar}.{beat}") {
            warn!("Failed to format transport beat readout: {err}");
        }
        for mut txt in &mut beat_txt_q {
            if txt.0 != snap.fmt_buf {
                txt.0.clone_from(&snap.fmt_buf);
            }
        }
        snap.last_bar = bar;
        snap.last_beat = beat;
    }

    let is_editing_bpm = bpm_edit.as_deref().is_some_and(|e| e.editing);
    if !is_editing_bpm
        && (!snap.initialized
            || (transport.bpm - snap.last_shown_bpm).abs() >= BPM_DISPLAY_UPDATE_EPS)
    {
        use std::fmt::Write as _;
        snap.fmt_buf.clear();
        if let Err(err) = write!(snap.fmt_buf, "{:.1}", transport.bpm) {
            warn!("Failed to format transport BPM readout: {err}");
        }
        for mut txt in &mut bpm_txt_q {
            if txt.0 != snap.fmt_buf {
                txt.0.clone_from(&snap.fmt_buf);
            }
        }
        snap.last_shown_bpm = transport.bpm;
    }

    snap.initialized = true;
}

type ToggleableTopBtnItem = (
    Ref<'static, Interaction>,
    &'static mut BackgroundColor,
    Option<&'static Children>,
    Has<crate::ui::widgets::keyboard::KeyboardToggleButton>,
    Has<SelectToolButton>,
    Has<CableModeButton>,
);
type HoverBtnVisualQuery<'w, 's> = Query<
    'w,
    's,
    (Ref<'static, Interaction>, &'static mut BackgroundColor),
    (
        With<TopPanelHoverButton>,
        Without<TopPanelMenuEntry>,
        Without<crate::ui::widgets::keyboard::KeyboardToggleButton>,
        Without<SelectToolButton>,
        Without<CableModeButton>,
    ),
>;
type ToggleableTopBtnQuery<'w, 's> = Query<
    'w,
    's,
    ToggleableTopBtnItem,
    (
        With<TopPanelHoverButton>,
        Without<TopPanelMenuEntry>,
        Or<(
            With<crate::ui::widgets::keyboard::KeyboardToggleButton>,
            With<SelectToolButton>,
            With<CableModeButton>,
        )>,
    ),
>;
type MenuEntryHoverQuery<'w, 's> = Query<
    'w,
    's,
    (
        Ref<'static, Interaction>,
        &'static mut BackgroundColor,
        Option<&'static EditMenuItemKind>,
        Option<&'static Children>,
    ),
    (With<TopPanelMenuEntry>, Without<TopPanelHoverButton>),
>;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct EditMenuEnabledState {
    can_undo: bool,
    can_redo: bool,
    has_any_node: bool,
    can_group: bool,
    can_ungroup: bool,
    has_selection: bool,
}

impl EditMenuEnabledState {
    const fn is_enabled(self, kind: EditMenuItemKind) -> bool {
        match kind {
            EditMenuItemKind::Undo => self.can_undo,
            EditMenuItemKind::Redo => self.can_redo,
            EditMenuItemKind::SelectAll => self.has_any_node,
            EditMenuItemKind::Group => self.can_group,
            EditMenuItemKind::Ungroup => self.can_ungroup,
            EditMenuItemKind::Replace | EditMenuItemKind::Delete => self.has_selection,
            EditMenuItemKind::Fit => true,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TopBarModeVisualCache {
    initialized: bool,
    kb_visible: bool,
    box_select: bool,
    cable_mode: CableViewMode,
    dark: bool,
    edit_state: EditMenuEnabledState,
    clear_armed: bool,
}

const fn resolve_icon_btn_bg(
    palette: &ThemePalette,
    inter: Interaction,
    active_orange: bool,
) -> Color {
    match (active_orange, inter) {
        (true, Interaction::Hovered | Interaction::Pressed) => KEYBOARD_ACTIVE_HOVER_BG,
        (true, Interaction::None) => KEYBOARD_ACTIVE_BG,
        (false, Interaction::Pressed) => palette.top_bar_btn_pressed,
        (false, Interaction::Hovered) => palette.chassis_keycap_hover,
        (false, Interaction::None) => palette.chassis_keycap,
    }
}

const fn resolve_cable_btn_colors(
    palette: &ThemePalette,
    is_dark: bool,
    inter: Interaction,
    cable_mode: CableViewMode,
) -> (Color, Color) {
    let hovered = matches!(inter, Interaction::Hovered | Interaction::Pressed);
    let active_amber_icon = if is_dark {
        KEYBOARD_ACTIVE_ICON_DARK
    } else {
        KEYBOARD_ACTIVE_ICON_LIGHT
    };
    match cable_mode {
        CableViewMode::Smart => (
            resolve_icon_btn_bg(palette, inter, false),
            palette.ink_primary,
        ),
        CableViewMode::Front => (
            if hovered {
                KEYBOARD_ACTIVE_HOVER_BG
            } else {
                KEYBOARD_ACTIVE_BG
            },
            active_amber_icon,
        ),
        CableViewMode::Minimal => (
            if hovered {
                CABLE_MINIMAL_HOVER_BG
            } else {
                CABLE_MINIMAL_ACTIVE_BG
            },
            CABLE_MINIMAL_ICON,
        ),
    }
}

/// Alpha multiplier for dimmed disabled items inside `EditMenu`.
const DISABLED_MENU_ITEM_ALPHA: f32 = 0.45;

type TopBarModeResources<'w> = (
    Option<Res<'w, WorkspaceThemeMode>>,
    Option<Res<'w, CanvasToolMode>>,
    Option<Res<'w, CableViewMode>>,
    Option<Res<'w, crate::ui::undo::UndoStack>>,
    Option<Res<'w, TonaRackState>>,
    Option<Res<'w, ClearConfirmState>>,
);

type TopBarButtonVisualQueries<'w, 's> = (
    HoverBtnVisualQuery<'w, 's>,
    ToggleableTopBtnQuery<'w, 's>,
    MenuEntryHoverQuery<'w, 's>,
);

type TopBarHudStateQueries<'w, 's> = (
    Query<'w, 's, &'static Visibility, With<crate::ui::widgets::keyboard::VirtualKeyboardRoot>>,
    Query<'w, 's, (), With<NodeViewport>>,
    Query<'w, 's, &'static NodeId, (With<Selected>, With<NodeViewport>)>,
);

type EditMenuTextColorQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut TextColor, Has<EditMenuItemShortcut>),
    (
        Or<(With<EditMenuItemLabel>, With<EditMenuItemShortcut>)>,
        Without<ClearButtonText>,
    ),
>;

type TopBarMenuIconAndTextQueries<'w, 's> = (
    Query<'w, 's, &'static mut SvgIcon>,
    EditMenuTextColorQuery<'w, 's>,
    Query<
        'w,
        's,
        &'static mut TextColor,
        (
            With<ClearButtonText>,
            Without<EditMenuItemLabel>,
            Without<EditMenuItemShortcut>,
        ),
    >,
);

fn compute_edit_menu_enabled_state(
    undo_stack: Option<&crate::ui::undo::UndoStack>,
    state: Option<&TonaRackState>,
    all_nodes_q: &Query<(), With<NodeViewport>>,
    selected_q: &Query<&NodeId, (With<Selected>, With<NodeViewport>)>,
) -> EditMenuEnabledState {
    let mut sel_count = 0usize;
    let mut any_grouped = false;
    let mut first_group: Option<uuid::Uuid> = None;
    let mut all_same_group = true;
    for nid in selected_q {
        sel_count += 1;
        let gid = state
            .and_then(|s| s.nodes.get(&nid.0))
            .and_then(|nd| nd.group_id);
        if let Some(g) = gid {
            any_grouped = true;
            match first_group {
                None => first_group = Some(g),
                Some(prev) if prev != g => all_same_group = false,
                Some(_) => {}
            }
        } else {
            all_same_group = false;
        }
    }
    EditMenuEnabledState {
        can_undo: undo_stack.is_some_and(crate::ui::undo::UndoStack::can_undo),
        can_redo: undo_stack.is_some_and(crate::ui::undo::UndoStack::can_redo),
        has_any_node: !all_nodes_q.is_empty(),
        can_group: sel_count >= 2 && !all_same_group,
        can_ungroup: any_grouped,
        has_selection: sel_count >= 1,
    }
}

/// Applies theme-aware tactile hover/press states and highlights active keyboard, select, and cable tools.
pub fn update_top_panel_hover_visuals(
    modes: TopBarModeResources,
    (mut icon_btns, mut toggle_btns, mut menu_items): TopBarButtonVisualQueries,
    (kb_root_q, all_nodes_q, selected_q): TopBarHudStateQueries,
    (mut svg_q, mut edit_lbl_q, mut clear_lbl_q): TopBarMenuIconAndTextQueries,
    mut cache: Local<TopBarModeVisualCache>,
) {
    let theme_mode = WorkspaceThemeMode::resolve(modes.0.as_deref());
    let tool_mode = CanvasToolMode::resolve(modes.1.as_deref());
    let cable_mode = CableViewMode::resolve(modes.2.as_deref());
    let edit_state = compute_edit_menu_enabled_state(
        modes.3.as_deref(),
        modes.4.as_deref(),
        &all_nodes_q,
        &selected_q,
    );
    let clear_armed = modes
        .5
        .as_deref()
        .is_some_and(|c| c.pending_since.is_some());
    let palette = theme_mode.palette();

    let theme_changed = !cache.initialized || cache.dark != theme_mode.is_dark();
    let edit_state_changed = !cache.initialized || cache.edit_state != edit_state || theme_changed;
    let clear_state_changed =
        !cache.initialized || cache.clear_armed != clear_armed || theme_changed;
    for (inter, mut bg) in &mut icon_btns {
        if !theme_changed && !inter.is_changed() {
            continue;
        }
        let target = resolve_icon_btn_bg(&palette, *inter, false);
        if bg.0 != target {
            bg.0 = target;
        }
    }

    let next_snap = TopBarModeVisualCache {
        initialized: true,
        kb_visible: kb_root_q.iter().any(|v| *v == Visibility::Visible),
        box_select: tool_mode.is_box_select(),
        cable_mode,
        dark: theme_mode.is_dark(),
        edit_state,
        clear_armed,
    };
    let toggle_state_changed = cache.kb_visible != next_snap.kb_visible
        || cache.box_select != next_snap.box_select
        || cache.cable_mode != next_snap.cable_mode
        || theme_changed;
    let any_inter_changed = toggle_btns.iter().any(|(inter, ..)| inter.is_changed());
    if toggle_state_changed || any_inter_changed {
        let active_amber_icon = if next_snap.dark {
            KEYBOARD_ACTIVE_ICON_DARK
        } else {
            KEYBOARD_ACTIVE_ICON_LIGHT
        };
        for (inter, mut bg, children, is_kb, is_sel, is_cable) in &mut toggle_btns {
            let (target_bg, target_icon_col) = if is_cable {
                resolve_cable_btn_colors(&palette, next_snap.dark, *inter, cable_mode)
            } else {
                let active = (is_kb && next_snap.kb_visible) || (is_sel && next_snap.box_select);
                let icon_c = if active {
                    active_amber_icon
                } else {
                    palette.ink_primary
                };
                (resolve_icon_btn_bg(&palette, *inter, active), icon_c)
            };
            if bg.0 != target_bg {
                bg.0 = target_bg;
            }
            if let Some(children) = children {
                for child in children.iter() {
                    if let Ok(mut icon) = svg_q.get_mut(child)
                        && icon.color != target_icon_col
                    {
                        icon.color = target_icon_col;
                    }
                }
            }
        }
    }

    if clear_state_changed {
        let target_clear_col = if clear_armed {
            Theme::ACCENT_ERROR
        } else {
            palette.ink_primary
        };
        for mut tc in &mut clear_lbl_q {
            if tc.0 != target_clear_col {
                tc.0 = target_clear_col;
            }
        }
    }

    let disabled_ink = palette.ink_muted.with_alpha(DISABLED_MENU_ITEM_ALPHA);
    for (inter, mut bg, edit_kind_opt, children) in &mut menu_items {
        let enabled = edit_kind_opt.is_none_or(|kind| edit_state.is_enabled(*kind));
        if edit_kind_opt.is_some()
            && edit_state_changed
            && let Some(children) = children
        {
            for child in children.iter() {
                if let Ok(mut icon) = svg_q.get_mut(child) {
                    let want = if enabled {
                        palette.ink_primary
                    } else {
                        disabled_ink
                    };
                    if icon.color != want {
                        icon.color = want;
                    }
                }
                if let Ok((mut tc, is_shortcut)) = edit_lbl_q.get_mut(child) {
                    let want = if !enabled {
                        disabled_ink
                    } else if is_shortcut {
                        palette.ink_muted
                    } else {
                        palette.ink_primary
                    };
                    if tc.0 != want {
                        tc.0 = want;
                    }
                }
            }
        }
        if !inter.is_changed() && !edit_state_changed {
            continue;
        }
        let target = if enabled {
            match *inter {
                Interaction::Pressed => palette.top_bar_btn_pressed,
                Interaction::Hovered => palette.chassis_keycap_hover,
                Interaction::None => Color::NONE,
            }
        } else {
            Color::NONE
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }

    *cache = next_snap;
}
