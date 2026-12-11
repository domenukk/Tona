//! Runtime interaction, octave/hold/chord performance controls, and HUD scale sync for the virtual keyboard.

use std::collections::HashSet;

use bevy::{prelude::*, window::WindowResized};
use vut::Interaction;

use super::{
    DEFAULT_VIEWPORT_WIDTH, GridKeybedContainer, HEADER_PILL_BG, HEADER_PILL_HOVER_BG,
    HEADER_PILL_PRESSED_BG, KEYBOARD_BORDER_RADIUS, KEYBOARD_BORDER_WIDTH, KEYBOARD_BOTTOM_OFFSET,
    KeyboardBaseFont, KeyboardBaseNode, KeyboardChordModeButton, KeyboardChordModeText,
    KeyboardCloseButton, KeyboardHeaderPill, KeyboardHoldButton, KeyboardHoldIcon,
    KeyboardHoldText, KeyboardLayoutModeButton, KeyboardLayoutModeIcon, KeyboardLayoutModeText,
    KeyboardOctaveButton, KeyboardOctaveText, KeyboardToggleButton, PIANO_BLACK_NOTE_BASE,
    PIANO_WHITE_NOTE_BASE, PianoKeybedContainer, VirtualKey, VirtualKeyboardMode,
    VirtualKeyboardRoot, resting_key_colors,
};
use crate::ui::{keybindings::TextInputOrModalGuard, theme::Theme};

const MIN_KB_UI_SCALE: f32 = 0.20;
const MAX_KB_UI_SCALE: f32 = 5.0;
const MIN_WINDOW_SCALE_FACTOR: f32 = 0.01;
const HALF_EXTENT_SCALE: f32 = 0.5;
const SCALE_SYNC_EPS: f32 = 1e-4;
const PILL_REST_BG: Color = HEADER_PILL_BG;
const PILL_REST_TEXT: Color = Color::srgb(0.76, 0.82, 0.90);
const HOLD_ACTIVE_BG: Color = Color::srgba(0.0, 0.62, 0.38, 0.34);
const HOLD_ACTIVE_TEXT: Color = Color::srgb(0.16, 0.94, 0.66);
const CHORD_ACTIVE_BG: Color = Color::srgba(1.0, 0.31, 0.0, 0.32);
const CHORD_ACTIVE_TEXT: Color = Color::srgb(1.0, 0.58, 0.24);

/// Starting `note_index` for the 16 grid-mode melodic keys (`16..32`).
const GRID_KEY_NOTE_BASE: usize = 16;

/// `(note_name, octave_offset, key_hint)` for the 15 white piano keys (`note_index` `100..115`).
const PIANO_WHITE_KEY_SPECS: [(&str, i32, &str); 15] = [
    ("C", 0, "Z"),
    ("D", 0, "X"),
    ("E", 0, "C"),
    ("F", 0, "V"),
    ("G", 0, "B"),
    ("A", 0, "N"),
    ("B", 0, "M"),
    ("C", 1, "Q"),
    ("D", 1, "W"),
    ("E", 1, "E"),
    ("F", 1, "R"),
    ("G", 1, "T"),
    ("A", 1, "Y"),
    ("B", 1, "U"),
    ("C", 2, "I"),
];

/// `(note_name, octave_offset, key_hint)` for the 16 grid-mode keys (`note_index` `16..32`).
const GRID_KEY_SPECS: [(&str, i32, &str); 16] = [
    ("C", 1, "Q"),
    ("D", 1, "W"),
    ("E", 1, "E"),
    ("F", 1, "R"),
    ("G", 1, "T"),
    ("A", 1, "Y"),
    ("B", 1, "U"),
    ("C", 2, "I"),
    ("C", 0, "A"),
    ("C#", 0, "S"),
    ("D#", 0, "D"),
    ("F", 0, "F"),
    ("F#", 0, "G"),
    ("G#", 0, "H"),
    ("A#", 0, "J"),
    ("C", 1, "K"),
];

/// Formats the octave-aware key label (such as `"C5\nZ"`) for a melodic virtual key.
#[must_use]
pub(super) fn melodic_key_label(note_index: usize, base_octave: i32) -> Option<String> {
    if let Some(white_idx) = note_index.checked_sub(PIANO_WHITE_NOTE_BASE)
        && let Some(&(note, oct_offset, key_hint)) = PIANO_WHITE_KEY_SPECS.get(white_idx)
    {
        return Some(format!("{note}{}\n{key_hint}", base_octave + oct_offset));
    }
    if let Some(grid_idx) = note_index.checked_sub(GRID_KEY_NOTE_BASE)
        && let Some(&(note, oct_offset, key_hint)) = GRID_KEY_SPECS.get(grid_idx)
    {
        return Some(format!("{note}{}\n{key_hint}", base_octave + oct_offset));
    }
    None
}

type PianoToggleQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<PianoKeybedContainer>,
        Without<GridKeybedContainer>,
        Without<super::PadGridContainer>,
    ),
>;
type GridToggleQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<GridKeybedContainer>,
        Without<PianoKeybedContainer>,
        Without<super::PadGridContainer>,
    ),
>;
type PadsToggleQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<super::PadGridContainer>,
        Without<PianoKeybedContainer>,
        Without<GridKeybedContainer>,
    ),
>;

type KeyboardModeContainerQueries<'w, 's> = (
    PianoToggleQuery<'w, 's>,
    GridToggleQuery<'w, 's>,
    PadsToggleQuery<'w, 's>,
);

/// Cycles between `Piano`, `Grid`, `Keys` (full-width piano), and `Pads` (full-width 4×4 MPC pads).
pub fn handle_keyboard_mode_toggle(
    btn_q: Query<&Interaction, (Changed<Interaction>, With<KeyboardLayoutModeButton>)>,
    window_q: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut root_q: Query<&mut VirtualKeyboardMode, With<VirtualKeyboardRoot>>,
    (mut piano_q, mut grid_q, mut pads_q): KeyboardModeContainerQueries,
    mut label_q: Query<&mut Text, With<KeyboardLayoutModeText>>,
    mut mode_icon_q: Query<
        &mut crate::ui::widgets::svg_icons::SvgIcon,
        With<KeyboardLayoutModeIcon>,
    >,
) {
    if !btn_q.iter().any(|i| *i == Interaction::Pressed) {
        return;
    }
    let is_portrait = window_q
        .iter()
        .next()
        .is_some_and(|w| w.width() > 0.0 && w.width() < super::KEYBOARD_PORTRAIT_MAX_W_PX);
    for mut mode in &mut root_q {
        *mode = mode.next(is_portrait);
        let next_mode = *mode;
        let show_piano = matches!(
            next_mode,
            VirtualKeyboardMode::Piano | VirtualKeyboardMode::KeysOnly
        );
        let show_grid = next_mode == VirtualKeyboardMode::Grid;
        let show_pads = match next_mode {
            VirtualKeyboardMode::PadsOnly => true,
            VirtualKeyboardMode::Piano => !is_portrait,
            VirtualKeyboardMode::KeysOnly | VirtualKeyboardMode::Grid => false,
        };
        for mut n in &mut piano_q {
            n.display = if show_piano {
                Display::Flex
            } else {
                Display::None
            };
        }
        for mut n in &mut grid_q {
            n.display = if show_grid {
                Display::Flex
            } else {
                Display::None
            };
        }
        for mut n in &mut pads_q {
            n.display = if show_pads {
                Display::Flex
            } else {
                Display::None
            };
        }
        for mut t in &mut label_q {
            **t = next_mode.label().to_string();
        }
        let next_icon = match next_mode {
            VirtualKeyboardMode::PadsOnly | VirtualKeyboardMode::Grid => {
                crate::ui::widgets::svg_icons::SvgIconKind::PadsGrid
            }
            VirtualKeyboardMode::Piano | VirtualKeyboardMode::KeysOnly => {
                crate::ui::widgets::svg_icons::SvgIconKind::PianoKeys
            }
        };
        for mut icon in &mut mode_icon_q {
            icon.kind = next_icon;
        }
    }
}

type OctaveBtnQuery<'w, 's> =
    Query<'w, 's, (&'static Interaction, &'static KeyboardOctaveButton), Changed<Interaction>>;
type HoldBtnQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (
        Changed<Interaction>,
        With<KeyboardHoldButton>,
        Without<KeyboardChordModeButton>,
    ),
>;
type ChordBtnQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (
        Changed<Interaction>,
        With<KeyboardChordModeButton>,
        Without<KeyboardHoldButton>,
    ),
>;
type OctaveTextQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Text,
    (
        With<KeyboardOctaveText>,
        Without<KeyboardHoldText>,
        Without<KeyboardChordModeText>,
    ),
>;
type HoldTextQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Text, &'static mut TextColor),
    (
        With<KeyboardHoldText>,
        Without<KeyboardOctaveText>,
        Without<KeyboardChordModeText>,
    ),
>;
type ChordTextQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Text, &'static mut TextColor),
    (
        With<KeyboardChordModeText>,
        Without<KeyboardOctaveText>,
        Without<KeyboardHoldText>,
    ),
>;
type KeyLabelTextQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Text,
    (
        Without<KeyboardOctaveText>,
        Without<KeyboardHoldText>,
        Without<KeyboardChordModeText>,
    ),
>;

/// Grouped text and key queries for [`handle_keyboard_performance_controls`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct KeyboardControlTextParams<'w, 's> {
    oct_txt_q: OctaveTextQuery<'w, 's>,
    hold_txt_q: HoldTextQuery<'w, 's>,
    hold_icon_q:
        Query<'w, 's, &'static mut crate::ui::widgets::svg_icons::SvgIcon, With<KeyboardHoldIcon>>,
    chord_txt_q: ChordTextQuery<'w, 's>,
    key_q: Query<'w, 's, (&'static VirtualKey, &'static Children)>,
    key_txt_q: KeyLabelTextQuery<'w, 's>,
}

impl std::fmt::Debug for KeyboardControlTextParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyboardControlTextParams")
            .finish_non_exhaustive()
    }
}

type HeaderPillHoverQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (
        Changed<Interaction>,
        With<KeyboardHeaderPill>,
        Without<KeyboardHoldButton>,
        Without<KeyboardChordModeButton>,
    ),
>;

type HeaderControlButtonQueries<'w, 's> = (
    OctaveBtnQuery<'w, 's>,
    HoldBtnQuery<'w, 's>,
    ChordBtnQuery<'w, 's>,
    HeaderPillHoverQuery<'w, 's>,
);

/// Handles Octave shift (`Oct -` / `Oct +`), `Hold` latch toggle, `Chord` mode cycling,
/// and tactile hover feedback on dark OLED header controls.
pub fn handle_keyboard_performance_controls(
    (oct_q, mut hold_q, mut chord_q, mut hover_pills_q): HeaderControlButtonQueries,
    mut text_params: KeyboardControlTextParams,
    mut midi_map: Option<ResMut<crate::modules::keyboard_input::logic::KeyboardMidiMap>>,
    state: Option<Res<crate::core::state::TonaRackState>>,
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
) {
    for (inter, mut bg) in &mut hover_pills_q {
        let target = match *inter {
            Interaction::Pressed => HEADER_PILL_PRESSED_BG,
            Interaction::Hovered => HEADER_PILL_HOVER_BG,
            Interaction::None => HEADER_PILL_BG,
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }

    if oct_q.is_empty() && hold_q.is_empty() && chord_q.is_empty() {
        return;
    }
    let Some(ref mut map) = midi_map else {
        return;
    };

    let mut oct_delta = 0;
    for (inter, oct_btn) in &oct_q {
        if *inter == Interaction::Pressed {
            oct_delta += oct_btn.delta;
        }
    }
    if oct_delta != 0 {
        let new_oct = map.shift_octave(oct_delta);
        let oct_readout = format!("C{new_oct}");
        for mut txt in &mut text_params.oct_txt_q {
            if **txt != oct_readout {
                txt.0.clone_from(&oct_readout);
            }
        }
        for (vkey, children) in &text_params.key_q {
            if let Some(expected_label) = melodic_key_label(vkey.note_index, new_oct) {
                for &child in children {
                    if let Ok(mut txt) = text_params.key_txt_q.get_mut(child)
                        && **txt != expected_label
                    {
                        txt.0.clone_from(&expected_label);
                    }
                }
            }
        }
    }

    let mut hold_toggled = false;
    for (inter, mut bg) in &mut hold_q {
        if *inter == Interaction::Pressed {
            map.hold_latch = !map.hold_latch;
            hold_toggled = true;
        }
        let target = if map.hold_latch {
            HOLD_ACTIVE_BG
        } else if *inter == Interaction::Hovered {
            HEADER_PILL_HOVER_BG
        } else {
            PILL_REST_BG
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }
    if hold_toggled {
        if !map.hold_latch {
            crate::modules::keyboard_input::logic::release_latched_keyboard_notes(
                map,
                state.as_deref(),
                backend.as_deref(),
            );
        }
        let target_label = "Hold";
        let target_col = if map.hold_latch {
            HOLD_ACTIVE_TEXT
        } else {
            PILL_REST_TEXT
        };
        for (mut txt, mut col) in &mut text_params.hold_txt_q {
            if **txt != target_label {
                **txt = target_label.to_string();
            }
            if col.0 != target_col {
                col.0 = target_col;
            }
        }
        for mut icon in &mut text_params.hold_icon_q {
            if icon.color != target_col {
                icon.color = target_col;
            }
        }
    }

    let mut chord_cycled = false;
    for (inter, mut bg) in &mut chord_q {
        if *inter == Interaction::Pressed {
            map.chord_mode = map.chord_mode.next();
            chord_cycled = true;
        }
        let is_active =
            map.chord_mode != crate::modules::keyboard_input::logic::KeyboardChordMode::Off;
        let target = if is_active {
            CHORD_ACTIVE_BG
        } else if *inter == Interaction::Hovered {
            HEADER_PILL_HOVER_BG
        } else {
            PILL_REST_BG
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }
    if chord_cycled {
        let is_active =
            map.chord_mode != crate::modules::keyboard_input::logic::KeyboardChordMode::Off;
        let label = map.chord_mode.label();
        let target_col = if is_active {
            CHORD_ACTIVE_TEXT
        } else {
            PILL_REST_TEXT
        };
        for (mut txt, mut col) in &mut text_params.chord_txt_q {
            if **txt != label {
                **txt = label.to_string();
            }
            if col.0 != target_col {
                col.0 = target_col;
            }
        }
    }
}

const fn scale_val_px(val: Val, scale: f32) -> Val {
    match val {
        Val::Px(v) => Val::Px(v * scale),
        other => other,
    }
}

const fn scale_ui_rect(rect: UiRect, scale: f32) -> UiRect {
    UiRect {
        left: scale_val_px(rect.left, scale),
        right: scale_val_px(rect.right, scale),
        top: scale_val_px(rect.top, scale),
        bottom: scale_val_px(rect.bottom, scale),
    }
}

const fn scale_corner_radius(corner: bevy::ui::CornerRadius, scale: f32) -> bevy::ui::CornerRadius {
    bevy::ui::CornerRadius {
        x: scale_val_px(corner.x, scale),
        y: scale_val_px(corner.y, scale),
    }
}

const fn scale_border_radius(radius: BorderRadius, scale: f32) -> BorderRadius {
    BorderRadius {
        top_left: scale_corner_radius(radius.top_left, scale),
        top_right: scale_corner_radius(radius.top_right, scale),
        bottom_right: scale_corner_radius(radius.bottom_right, scale),
        bottom_left: scale_corner_radius(radius.bottom_left, scale),
    }
}

fn sync_scaled_node_px(target: &mut Mut<'_, Node>, base: &Node, scale: f32) {
    let left = scale_val_px(base.left, scale);
    let right = scale_val_px(base.right, scale);
    let top = scale_val_px(base.top, scale);
    let bottom = scale_val_px(base.bottom, scale);
    let width = scale_val_px(base.width, scale);
    let height = scale_val_px(base.height, scale);
    let min_width = scale_val_px(base.min_width, scale);
    let min_height = scale_val_px(base.min_height, scale);
    let max_width = scale_val_px(base.max_width, scale);
    let max_height = scale_val_px(base.max_height, scale);
    let margin = scale_ui_rect(base.margin, scale);
    let padding = scale_ui_rect(base.padding, scale);
    let border = scale_ui_rect(base.border, scale);
    let row_gap = scale_val_px(base.row_gap, scale);
    let column_gap = scale_val_px(base.column_gap, scale);
    let border_radius = scale_border_radius(base.border_radius, scale);

    if target.left != left
        || target.right != right
        || target.top != top
        || target.bottom != bottom
        || target.width != width
        || target.height != height
        || target.min_width != min_width
        || target.min_height != min_height
        || target.max_width != max_width
        || target.max_height != max_height
        || target.margin != margin
        || target.padding != padding
        || target.border != border
        || target.row_gap != row_gap
        || target.column_gap != column_gap
        || target.border_radius != border_radius
    {
        target.left = left;
        target.right = right;
        target.top = top;
        target.bottom = bottom;
        target.width = width;
        target.height = height;
        target.min_width = min_width;
        target.min_height = min_height;
        target.max_width = max_width;
        target.max_height = max_height;
        target.margin = margin;
        target.padding = padding;
        target.border = border;
        target.row_gap = row_gap;
        target.column_gap = column_gap;
        target.border_radius = border_radius;
    }
}

/// Default desktop viewport height assumed when no `PrimaryWindow` is mounted.
const DEFAULT_VIEWPORT_HEIGHT: f32 = 900.0;

/// Cached layout state preventing idle-frame virtual keyboard scaling sweeps.
#[derive(Debug, Default)]
pub struct KeyboardHudScaleCache {
    last_scale: f32,
    last_viewport_width: f32,
    last_viewport_height: f32,
    last_user_scale: f32,
    last_expanded: bool,
    last_mode: Option<VirtualKeyboardMode>,
}

type KeyboardAddedFilter = Or<(
    Added<VirtualKeyboardRoot>,
    Added<KeyboardBaseNode>,
    Added<KeyboardBaseFont>,
)>;

type KeyboardChildNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static KeyboardBaseNode,
        Has<super::KeyboardRangeThumb>,
        Has<super::expression_pad::KeyboardExpressionPuck>,
    ),
    (
        Without<VirtualKeyboardRoot>,
        Without<super::PadGridContainer>,
        Without<PianoKeybedContainer>,
        Without<VirtualKey>,
        Without<super::KeyboardHeaderTitleText>,
    ),
>;

type ResponsiveKeybedQueries<'w, 's> = (
    Query<'w, 's, &'static mut Node, (With<super::PadGridContainer>, Without<VirtualKeyboardRoot>)>,
    Query<
        'w,
        's,
        &'static mut Node,
        (
            With<PianoKeybedContainer>,
            Without<super::PadGridContainer>,
            Without<VirtualKeyboardRoot>,
        ),
    >,
    Query<
        'w,
        's,
        (&'static VirtualKey, &'static mut Node),
        (
            Without<VirtualKeyboardRoot>,
            Without<super::PadGridContainer>,
            Without<PianoKeybedContainer>,
        ),
    >,
);

type KeyboardTitleQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Text, &'static mut Node),
    (
        With<super::KeyboardHeaderTitleText>,
        Without<VirtualKeyboardRoot>,
        Without<super::PadGridContainer>,
        Without<PianoKeybedContainer>,
        Without<VirtualKey>,
    ),
>;

type KeyboardScaleTextQueries<'w, 's> = (
    Query<'w, 's, (&'static mut TextFont, &'static KeyboardBaseFont)>,
    KeyboardTitleQuery<'w, 's>,
);

const PORTRAIT_MUTUAL_CLOSE_MAX_W_PX: f32 = 700.0;

/// Keeps the virtual keyboard HUD zoom-invariant and responsive across desktop and touch screens.
pub fn sync_keyboard_hud_scale(
    (ui_scale, sizing_opt, mut resize_events): (
        Option<Res<UiScale>>,
        Option<ResMut<super::KeyboardSizingState>>,
        MessageReader<WindowResized>,
    ),
    (window_q, added_q): (
        Query<&Window, With<bevy::window::PrimaryWindow>>,
        Query<(), KeyboardAddedFilter>,
    ),
    mut root_q: Query<(&mut Node, Option<&VirtualKeyboardMode>), With<VirtualKeyboardRoot>>,
    mut child_node_q: KeyboardChildNodeQuery,
    mut responsive_q: ResponsiveKeybedQueries,
    (mut font_q, mut title_q): KeyboardScaleTextQueries,
    mut cache: Local<KeyboardHudScaleCache>,
) {
    let resized = resize_events.read().last().map(|e| (e.width, e.height));
    let clamped = ui_scale.map_or(1.0, |s| s.0.clamp(MIN_KB_UI_SCALE, MAX_KB_UI_SCALE));
    let (viewport_width, viewport_height) = resized.unwrap_or_else(|| {
        window_q
            .iter()
            .next()
            .map_or((DEFAULT_VIEWPORT_WIDTH, DEFAULT_VIEWPORT_HEIGHT), |w| {
                (w.width(), w.height())
            })
    });
    let active_mode = root_q
        .iter()
        .find_map(|(_, m)| m.copied())
        .unwrap_or(VirtualKeyboardMode::Piano);
    let (user_scale, live_expanded) = sizing_opt
        .as_deref()
        .map_or((1.0, false), |s| (s.user_scale, s.live_expanded));

    let changed = resized.is_some()
        || (clamped - cache.last_scale).abs() > SCALE_SYNC_EPS
        || (viewport_width - cache.last_viewport_width).abs() > SCALE_SYNC_EPS
        || (viewport_height - cache.last_viewport_height).abs() > SCALE_SYNC_EPS
        || (user_scale - cache.last_user_scale).abs() > SCALE_SYNC_EPS
        || live_expanded != cache.last_expanded
        || cache.last_mode != Some(active_mode);
    if !changed && added_q.is_empty() {
        return;
    }
    cache.last_scale = clamped;
    cache.last_viewport_width = viewport_width;
    cache.last_viewport_height = viewport_height;
    cache.last_user_scale = user_scale;
    cache.last_expanded = live_expanded;
    cache.last_mode = Some(active_mode);

    let is_portrait = viewport_width > 0.0 && viewport_width < super::KEYBOARD_PORTRAIT_MAX_W_PX;
    let is_landscape_mobile = viewport_width >= super::KEYBOARD_PORTRAIT_MAX_W_PX
        && viewport_height > 0.0
        && viewport_height <= super::live_controls::KEYBOARD_LANDSCAPE_LIVE_MAX_H_PX;
    let compact_header = is_portrait || is_landscape_mobile;
    let header_title = match active_mode {
        VirtualKeyboardMode::Piano if is_portrait => "Piano",
        VirtualKeyboardMode::Piano => "Drum Pads & Piano",
        VirtualKeyboardMode::KeysOnly => "Piano",
        VirtualKeyboardMode::PadsOnly => "Pads",
        VirtualKeyboardMode::Grid => "Grid",
    };
    let title_display = if compact_header {
        Display::None
    } else {
        Display::Flex
    };
    for (mut txt, mut node) in &mut title_q {
        if txt.0 != header_title {
            txt.0 = header_title.to_string();
        }
        if node.display != title_display {
            node.display = title_display;
        }
    }

    let inv_scale = 1.0 / clamped;
    for (mut node, base, is_range_thumb, is_expr_puck) in &mut child_node_q {
        let saved_left = node.left;
        let saved_width = node.width;
        let saved_top = node.top;
        sync_scaled_node_px(&mut node, &base.0, inv_scale);
        if is_range_thumb {
            node.left = saved_left;
            node.width = saved_width;
        }
        if is_expr_puck {
            node.left = saved_left;
            node.top = saved_top;
        }
    }

    let mut fallback_sizing = super::KeyboardSizingState {
        user_scale,
        live_expanded,
        ..Default::default()
    };
    let sizing_ref: &mut super::KeyboardSizingState = match sizing_opt {
        Some(mut r) => {
            let (deck_w, pad_px) = super::live_controls::apply_responsive_keybed_geometry(
                (active_mode, viewport_width, viewport_height, inv_scale),
                &mut r,
                &mut responsive_q.0,
                &mut responsive_q.1,
                &mut responsive_q.2,
                &mut font_q,
            );
            apply_root_deck_frame(&mut root_q, viewport_width, inv_scale, deck_w, pad_px);
            return;
        }
        None => &mut fallback_sizing,
    };
    let (deck_w, pad_px) = super::live_controls::apply_responsive_keybed_geometry(
        (active_mode, viewport_width, viewport_height, inv_scale),
        sizing_ref,
        &mut responsive_q.0,
        &mut responsive_q.1,
        &mut responsive_q.2,
        &mut font_q,
    );
    apply_root_deck_frame(&mut root_q, viewport_width, inv_scale, deck_w, pad_px);
}

fn apply_root_deck_frame(
    root_q: &mut Query<(&mut Node, Option<&VirtualKeyboardMode>), With<VirtualKeyboardRoot>>,
    viewport_width: f32,
    inv_scale: f32,
    deck_w: f32,
    pad_px: f32,
) {
    let bottom_px = if viewport_width < super::KEYBOARD_PORTRAIT_MAX_W_PX {
        8.0
    } else {
        KEYBOARD_BOTTOM_OFFSET
    };
    for (mut node, _) in root_q.iter_mut() {
        let bottom = Val::Px(bottom_px * inv_scale);
        let left = Val::Px((viewport_width - deck_w).max(0.0) * 0.5 * inv_scale);
        let width = Val::Px(deck_w * inv_scale);
        let max_width = Val::Px(viewport_width * inv_scale);
        let padding = UiRect::all(Val::Px(pad_px * inv_scale));
        let border = UiRect::all(Val::Px(KEYBOARD_BORDER_WIDTH * inv_scale));
        let border_radius = BorderRadius::all(Val::Px(KEYBOARD_BORDER_RADIUS * inv_scale));
        if node.bottom != bottom
            || node.left != left
            || node.width != width
            || node.max_width != max_width
            || node.height != Val::Auto
            || node.padding != padding
            || node.border != border
            || node.border_radius != border_radius
        {
            node.bottom = bottom;
            node.left = left;
            node.width = width;
            node.max_width = max_width;
            node.height = Val::Auto;
            node.padding = padding;
            node.border = border;
            node.border_radius = border_radius;
        }
    }
}

type CloseButtonInteractionQuery<'w, 's> = Query<
    'w,
    's,
    &'static Interaction,
    (
        Changed<Interaction>,
        With<KeyboardCloseButton>,
        Without<KeyboardToggleButton>,
    ),
>;

type KeyboardEscapeContext<'w, 's> = (
    Option<Res<'w, ButtonInput<KeyCode>>>,
    TextInputOrModalGuard<'w, 's>,
    Option<ResMut<'w, crate::ui::keybindings::EscapeKeyLatch>>,
    Query<'w, 's, &'static Node, With<crate::ui::file_browser::FileBrowserPanel>>,
    Query<'w, 's, (), With<crate::ui::widgets::Selected>>,
);

/// Toggles virtual keyboard visibility from `TopPanel`'s `KeyboardToggleButton` or closes it
/// from the deck's header `×` button or `Escape`, dismissing any open `ContextMenu` / dropdowns when shown.
pub fn handle_keyboard_toggle(
    mut commands: Commands,
    button_query: Query<&Interaction, (Changed<Interaction>, With<KeyboardToggleButton>)>,
    close_query: CloseButtonInteractionQuery,
    mut keyboard_query: Query<&mut Visibility, With<VirtualKeyboardRoot>>,
    (keyboard, guard, mut escape_latch, fb_q, selected_q): KeyboardEscapeContext,
) {
    let toggle_pressed = button_query.iter().any(|i| *i == Interaction::Pressed);
    let close_pressed = close_query.iter().any(|i| *i == Interaction::Pressed);
    let esc_close = !toggle_pressed
        && !close_pressed
        && !guard.is_blocking_shortcuts()
        && !escape_latch
            .as_deref()
            .is_some_and(crate::ui::keybindings::EscapeKeyLatch::is_consumed)
        && selected_q.is_empty()
        && fb_q.iter().all(|n| n.display == Display::None)
        && keyboard
            .as_deref()
            .is_some_and(|kb| kb.just_pressed(KeyCode::Escape));
    if !toggle_pressed && !close_pressed && !esc_close {
        return;
    }
    let mut hid_by_esc = false;
    for mut visibility in &mut keyboard_query {
        let now_visible = if close_pressed || esc_close {
            false
        } else {
            *visibility == Visibility::Hidden
        };
        if esc_close && *visibility != Visibility::Hidden {
            hid_by_esc = true;
        }
        *visibility = if now_visible {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if now_visible {
            commands.queue(|world: &mut World| {
                #[cfg(feature = "std")]
                crate::ui::top_panel::close_top_panel_dropdowns(world);
                if let Some(mut cm) =
                    world.get_resource_mut::<crate::ui::context_menu::ContextMenuState>()
                    && cm.is_open
                {
                    cm.is_open = false;
                }
                let is_portrait = world
                    .query_filtered::<&Window, With<bevy::window::PrimaryWindow>>()
                    .iter(world)
                    .next()
                    .is_some_and(|w| w.width() > 0.0 && w.width() < PORTRAIT_MUTUAL_CLOSE_MAX_W_PX);
                if is_portrait {
                    let mut fb_q = world.query_filtered::<&mut Node, With<crate::ui::file_browser::FileBrowserPanel>>();
                    for mut fb_node in fb_q.iter_mut(world) {
                        if fb_node.display != Display::None {
                            fb_node.display = Display::None;
                        }
                    }
                }
            });
        }
    }
    if hid_by_esc && let Some(ref mut latch) = escape_latch {
        latch.consume();
    }
}

/// Reusable scratch buffers tracking virtual key presses and slide-to-play glissando.
#[derive(Default, Debug)]
pub struct VirtualKeyboardPressState {
    prev_pressed: HashSet<KeyCode>,
    curr_pressed: HashSet<KeyCode>,
    had_lit_keys: bool,
    glissando_active: bool,
}

type VirtualKeyboardRootStateQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static Node>,
        Option<&'static Visibility>,
        Option<&'static VirtualKeyboardMode>,
    ),
    With<VirtualKeyboardRoot>,
>;

type VirtualKeyStateQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static VirtualKey,
        &'static mut BackgroundColor,
        &'static mut BorderColor,
        &'static Interaction,
        Option<&'static bevy::ui::UiGlobalTransform>,
        Option<&'static ComputedNode>,
    ),
>;

#[must_use]
const fn is_key_in_active_mode(note_index: usize, mode: VirtualKeyboardMode) -> bool {
    if note_index < GRID_KEY_NOTE_BASE {
        matches!(
            mode,
            VirtualKeyboardMode::Piano | VirtualKeyboardMode::PadsOnly
        )
    } else if note_index >= PIANO_WHITE_NOTE_BASE {
        matches!(
            mode,
            VirtualKeyboardMode::Piano | VirtualKeyboardMode::KeysOnly
        )
    } else {
        matches!(mode, VirtualKeyboardMode::Grid)
    }
}

#[must_use]
fn point_hits_key_phys(
    pt_phys: Vec2,
    ugt: Option<&bevy::ui::UiGlobalTransform>,
    computed: Option<&ComputedNode>,
) -> bool {
    let (Some(ugt), Some(computed)) = (ugt, computed) else {
        return false;
    };
    let size = computed.size();
    if size.x <= 0.0 || size.y <= 0.0 {
        return false;
    }
    let half = size * HALF_EXTENT_SCALE;
    let center = ugt.translation;
    (pt_phys.x - center.x).abs() <= half.x && (pt_phys.y - center.y).abs() <= half.y
}

/// Resolves a physical-pixel touch or pointer position against visible `VirtualKey` bounds,
/// giving `ZIndex(2)` overhanging sharp keys priority over underlying natural keys.
fn collect_hit_key_at_phys_point(
    pt_phys: Vec2,
    active_mode: VirtualKeyboardMode,
    query: &VirtualKeyStateQuery,
    out_pressed: &mut HashSet<KeyCode>,
) {
    let mut hit_sharp_key = false;
    for (key, _, _, _, ugt, computed) in query {
        if key.note_index >= PIANO_BLACK_NOTE_BASE
            && is_key_in_active_mode(key.note_index, active_mode)
            && point_hits_key_phys(pt_phys, ugt, computed)
        {
            out_pressed.insert(key.key_code);
            hit_sharp_key = true;
        }
    }
    if hit_sharp_key {
        return;
    }
    for (key, _, _, _, ugt, computed) in query {
        if key.note_index < PIANO_BLACK_NOTE_BASE
            && is_key_in_active_mode(key.note_index, active_mode)
            && point_hits_key_phys(pt_phys, ugt, computed)
        {
            out_pressed.insert(key.key_code);
        }
    }
}

fn emit_synthetic_key_event(
    key_events: &mut MessageWriter<bevy::input::keyboard::KeyboardInput>,
    key_code: KeyCode,
    button_state: bevy::input::ButtonState,
) {
    key_events.write(bevy::input::keyboard::KeyboardInput {
        key_code,
        logical_key: bevy::input::keyboard::Key::Unidentified(
            bevy::input::keyboard::NativeKey::Unidentified,
        ),
        state: button_state,
        window: Entity::PLACEHOLDER,
        repeat: false,
        text: None,
    });
}

fn collect_pointer_and_touch_keys(
    active_mode: VirtualKeyboardMode,
    query: &VirtualKeyStateQuery,
    primary_win: Option<&Window>,
    (mouse_down, mouse_just_pressed): (bool, bool),
    touches: Option<&Touches>,
    state: &mut VirtualKeyboardPressState,
) {
    let win_scale = primary_win
        .map_or(1.0, Window::scale_factor)
        .max(MIN_WINDOW_SCALE_FACTOR);
    let any_computed_geom = query.iter().any(|(_, _, _, _, ugt, comp)| {
        ugt.is_some() && comp.is_some_and(|c| c.size().x > 0.0 && c.size().y > 0.0)
    });
    let has_touches = touches.is_some_and(|t| t.iter().next().is_some());

    if has_touches && any_computed_geom {
        if let Some(touches_res) = touches {
            for touch in touches_res.iter() {
                collect_hit_key_at_phys_point(
                    touch.position() * win_scale,
                    active_mode,
                    query,
                    &mut state.curr_pressed,
                );
            }
        }
        state.glissando_active = !state.curr_pressed.is_empty();
        return;
    }

    let cursor_phys = primary_win
        .and_then(Window::cursor_position)
        .map(|p| p * win_scale);
    let pointer_pressed_on_key = mouse_just_pressed
        && any_computed_geom
        && cursor_phys.is_some_and(|pt| {
            query.iter().any(|(k, _, _, _, ugt, comp)| {
                is_key_in_active_mode(k.note_index, active_mode)
                    && point_hits_key_phys(pt, ugt, comp)
            })
        });
    let any_direct_press = query.iter().any(|(k, _, _, i, _, _)| {
        is_key_in_active_mode(k.note_index, active_mode) && *i == Interaction::Pressed
    });
    if any_direct_press || pointer_pressed_on_key {
        state.glissando_active = true;
    } else if !mouse_down && !has_touches {
        state.glissando_active = false;
    }

    if state.glissando_active
        && mouse_down
        && any_computed_geom
        && let Some(pt_phys) = cursor_phys
    {
        collect_hit_key_at_phys_point(pt_phys, active_mode, query, &mut state.curr_pressed);
        return;
    }

    let allow_glissando_hover = state.glissando_active && (mouse_down || has_touches);
    let black_key_active = query.iter().any(|(k, _, _, i, _, _)| {
        k.note_index >= PIANO_BLACK_NOTE_BASE
            && is_key_in_active_mode(k.note_index, active_mode)
            && (*i == Interaction::Pressed || (allow_glissando_hover && *i == Interaction::Hovered))
    });

    for (key, _, _, interaction, _, _) in query {
        if !is_key_in_active_mode(key.note_index, active_mode) {
            continue;
        }
        let is_white_piano =
            (PIANO_WHITE_NOTE_BASE..PIANO_BLACK_NOTE_BASE).contains(&key.note_index);
        let is_gliss_hover = allow_glissando_hover
            && *interaction == Interaction::Hovered
            && !(is_white_piano && black_key_active);
        if *interaction == Interaction::Pressed || is_gliss_hover {
            state.curr_pressed.insert(key.key_code);
        }
    }
}

type KeyboardPointerResources<'w> = (
    Res<'w, ButtonInput<KeyCode>>,
    Option<Res<'w, ButtonInput<MouseButton>>>,
    Option<Res<'w, Touches>>,
);

/// Updates virtual keyboard visual state and emits MIDI key events across physical keys,
/// desktop pointer glissando, and multi-touch mobile chords & glissando.
///
/// Skips idle and hidden mutations and suppresses physical shortcuts while modals or text inputs are active.
pub fn update_virtual_keyboard(
    root_q: VirtualKeyboardRootStateQuery,
    mut query: VirtualKeyStateQuery,
    window_q: Query<&Window, With<bevy::window::PrimaryWindow>>,
    (keyboard, mouse_button, touches): KeyboardPointerResources,
    input_guard: TextInputOrModalGuard,
    mut key_events: MessageWriter<bevy::input::keyboard::KeyboardInput>,
    mut press_state: Local<VirtualKeyboardPressState>,
) {
    let suppress_physical = input_guard.is_blocking_shortcuts();
    let any_physical_down = !suppress_physical && keyboard.get_pressed().next().is_some();
    let root_vis_hidden = root_q
        .iter()
        .any(|(_, vis, _)| vis == Some(&Visibility::Hidden));
    let root_display_hidden = !root_q.is_empty()
        && root_q
            .iter()
            .all(|(node, _, _)| node.is_some_and(|n| n.display == Display::None));
    let root_hidden = root_vis_hidden || root_display_hidden;

    if root_hidden
        && !any_physical_down
        && press_state.prev_pressed.is_empty()
        && !press_state.had_lit_keys
    {
        press_state.glissando_active = false;
        return;
    }

    let active_mode = root_q
        .iter()
        .find_map(|(_, _, mode)| mode.copied())
        .unwrap_or(VirtualKeyboardMode::Piano);

    let state = &mut *press_state;
    state.curr_pressed.clear();

    if !root_hidden && !suppress_physical {
        let mouse_down = mouse_button
            .as_ref()
            .is_some_and(|m| m.pressed(MouseButton::Left));
        let mouse_just_pressed = mouse_button
            .as_ref()
            .is_some_and(|m| m.just_pressed(MouseButton::Left));
        collect_pointer_and_touch_keys(
            active_mode,
            &query,
            window_q.iter().next(),
            (mouse_down, mouse_just_pressed),
            touches.as_deref(),
            state,
        );
        for &key_code in &state.curr_pressed {
            if !state.prev_pressed.contains(&key_code) {
                emit_synthetic_key_event(
                    &mut key_events,
                    key_code,
                    bevy::input::ButtonState::Pressed,
                );
            }
        }
    } else {
        state.glissando_active = false;
    }

    for &key_code in state.prev_pressed.difference(&state.curr_pressed) {
        emit_synthetic_key_event(
            &mut key_events,
            key_code,
            bevy::input::ButtonState::Released,
        );
    }

    if root_hidden || (!any_physical_down && state.curr_pressed.is_empty() && !state.had_lit_keys) {
        std::mem::swap(&mut state.prev_pressed, &mut state.curr_pressed);
        return;
    }

    let mut any_lit_now = false;
    let active_border = BorderColor::from(Theme::ACCENT_PRIMARY);
    for (key, mut bg, mut border, _, _, _) in &mut query {
        let is_pressed = (!suppress_physical && keyboard.pressed(key.key_code))
            || state.curr_pressed.contains(&key.key_code);

        if is_pressed {
            any_lit_now = true;
            let active_bg: Color = key.color.into();
            if bg.0 != active_bg {
                bg.0 = active_bg;
            }
            if *border != active_border {
                *border = active_border;
            }
        } else {
            let (rest_bg, rest_border_col) = resting_key_colors(key);
            let rest_border = BorderColor::from(rest_border_col);
            if bg.0 != rest_bg {
                bg.0 = rest_bg;
            }
            if *border != rest_border {
                *border = rest_border;
            }
        }
    }

    state.had_lit_keys = any_lit_now;
    std::mem::swap(&mut state.prev_pressed, &mut state.curr_pressed);
}
