//! Virtual keyboard widget (4×4 Drum Pads + 2-octave piano / 2×8 isomorphic grid).

mod expression_pad;
mod live_controls;
mod systems;
#[cfg(test)]
mod tests;

use bevy::prelude::*;
pub use expression_pad::{
    KeyboardExpressionPad, KeyboardExpressionPuck, KeyboardExpressionReadout,
    handle_keyboard_expression_pad,
};
pub use live_controls::{
    KEYBOARD_LANDSCAPE_LIVE_MAX_H_PX, KEYBOARD_PORTRAIT_MAX_W_PX, KeyboardDragTracker,
    KeyboardSizingState, MAX_KEYBOARD_USER_SCALE, MIN_KEYBOARD_USER_SCALE,
    PORTRAIT_VISIBLE_BLACK_KEYS, PORTRAIT_VISIBLE_WHITE_KEYS, handle_keyboard_live_controls,
};
pub use systems::*;
use vut::{Button, Interaction};

use crate::ui::theme::{FixedLightSurfaceInk, FixedThemeSurface, Theme};

#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
/// Layout mode for the virtual performance deck:
/// - `Piano`: split 4×4 drum pads + 2-octave piano on wide screens (or 1-octave wide thumb piano on phones).
/// - `Grid`: 2×8 isomorphic QWERTY/ASDF pad grid.
/// - `KeysOnly`: full-width dedicated piano keys (maximum key width for live play).
/// - `PadsOnly`: full-width dedicated 4×4 finger-drumming pads.
pub enum VirtualKeyboardMode {
    #[default]
    Piano,
    Grid,
    KeysOnly,
    PadsOnly,
}

impl VirtualKeyboardMode {
    /// Cycles to the next layout mode (`Piano -> Grid -> KeysOnly -> PadsOnly -> Piano` on wide screens;
    /// `Piano -> PadsOnly -> Grid -> Piano` on narrow portrait phones).
    #[must_use]
    pub const fn next(self, is_portrait: bool) -> Self {
        if is_portrait {
            match self {
                Self::Piano | Self::KeysOnly => Self::PadsOnly,
                Self::PadsOnly => Self::Grid,
                Self::Grid => Self::Piano,
            }
        } else {
            match self {
                Self::Piano => Self::Grid,
                Self::Grid => Self::KeysOnly,
                Self::KeysOnly => Self::PadsOnly,
                Self::PadsOnly => Self::Piano,
            }
        }
    }

    /// Header pill caption for this mode.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Piano => "Piano",
            Self::Grid => "Grid",
            Self::KeysOnly => "Keys",
            Self::PadsOnly => "Pads",
        }
    }
}

#[derive(Component, Debug, Default)]
/// Root component for the virtual keyboard widget.
pub struct VirtualKeyboardRoot;

#[derive(Component, Debug, Default)]
/// Marker for the button that shows/hides the virtual keyboard (mounted in `TopPanel`).
pub struct KeyboardToggleButton;

#[derive(Component, Debug, Default)]
/// Marker for the header close (`×`) button that hides the virtual keyboard deck.
pub struct KeyboardCloseButton;

#[derive(Component, Debug, Default)]
/// Marker for standard dark-surface header pills that show hover feedback (`Oct -/+`, `Mode`, `×`).
pub struct KeyboardHeaderPill;

#[derive(Component, Debug, Default)]
/// Marker for the header button that switches between `Piano` and `Grid` keyboard layouts.
pub struct KeyboardLayoutModeButton;

#[derive(Component, Debug, Default)]
/// Marker for the text label inside `KeyboardLayoutModeButton`.
pub struct KeyboardLayoutModeText;

#[derive(Component, Debug, Clone, Copy)]
/// Button in the keyboard header that shifts the base octave down (`-1`) or up (`+1`).
pub struct KeyboardOctaveButton {
    /// Octave shift delta (`-1` or `+1`).
    pub delta: i32,
}

#[derive(Component, Debug, Default)]
/// Text readout showing the active base octave (`"C4"`).
pub struct KeyboardOctaveText;

#[derive(Component, Debug, Default)]
/// Button in the keyboard header that toggles hands-free note/chord hold latch.
pub struct KeyboardHoldButton;

#[derive(Component, Debug, Default)]
/// Text label inside `KeyboardHoldButton`.
pub struct KeyboardHoldText;

#[derive(Component, Debug, Default)]
/// Button in the keyboard header that cycles one-finger smart chord mode (`Off`, `Min7`, `Maj7`, `Sus4`, `5th`).
pub struct KeyboardChordModeButton;

#[derive(Component, Debug, Default)]
/// Text label inside `KeyboardChordModeButton`.
pub struct KeyboardChordModeText;

#[derive(Component, Debug, Clone, Copy)]
/// Dynamic octave-relative label on piano `C` root keys (`C{base + offset}\n{key_hint}`).
pub struct KeyboardOctaveKeyLabel {
    /// Pitch class prefix (`"C"`, `"D"`, ..., `"A#"`).
    pub pitch_name: &'static str,
    /// Octave offset relative to `KeyboardMidiMap::base_octave` (`0`, `1`, or `2`).
    pub octave_offset: i32,
    /// Physical keyboard key hint displayed on line 2 (`"Z"`, `"Q"`, `"I"`, etc.).
    pub key_hint: &'static str,
}

#[derive(Component, Debug, Default)]
/// Marker for the 4×4 drum-pad grid container.
pub struct PadGridContainer;

#[derive(Component, Debug, Default)]
/// Marker for the top-edge vertical drag handle resizing `VirtualKeyboardRoot`.
pub struct KeyboardResizeHandle;

#[derive(Component, Debug, Default)]
/// Marker for the header Live Expand / Shrink (`⤢` / `⤡`) toggle button.
pub struct KeyboardExpandButton;

#[derive(Component, Debug, Default)]
/// Marker for the SVG icon inside [`KeyboardExpandButton`].
pub struct KeyboardExpandIcon;

#[derive(Component, Debug, Default)]
/// Marker for the interactive `C1..C6` keyboard position/range slider strip.
pub struct KeyboardRangeStrip;

#[derive(Component, Debug, Default)]
/// Marker for the draggable active-octave window inside [`KeyboardRangeStrip`].
pub struct KeyboardRangeThumb;

#[derive(Component, Debug, Default)]
/// Marker for the label inside [`KeyboardRangeThumb`].
pub struct KeyboardRangeThumbText;

#[derive(Component, Debug, Default)]
/// Marker for the header `To: Auto` MIDI destination routing button.
pub struct KeyboardTargetButton;

#[derive(Component, Debug, Default)]
/// Dynamic header title label inside [`VirtualKeyboardRoot`] (`Piano`, `Grid`, `Pads`, or `Drum Pads & Piano`).
pub struct KeyboardHeaderTitleText;

#[derive(Component, Debug, Default)]
/// Marker for the caption inside [`KeyboardTargetButton`].
pub struct KeyboardTargetText;

#[derive(Component, Debug, Default)]
/// Marker for the 2-octave realistic piano keybed container.
pub struct PianoKeybedContainer;

#[derive(Component, Debug, Default)]
/// Marker for the 2×8 isomorphic QWERTY/ASDF grid keybed container.
pub struct GridKeybedContainer;

#[derive(Component, Debug)]
/// Component representing a single key on the virtual keyboard.
pub struct VirtualKey {
    /// The `KeyCode` associated with this virtual key.
    pub key_code: KeyCode,
    /// The index of the note (`0..16` drum pads, `16..32` grid keys, `100..115` piano white keys, `200..210` piano black keys).
    pub note_index: usize,
    /// The active color of the key.
    pub color: Srgba,
}

/// Baseline (`UiScale == 1.0`) `Node` metrics for zoom-invariant virtual keyboard HUD elements.
#[derive(Component, Debug, Clone)]
pub struct KeyboardBaseNode(pub Node);

/// Baseline (`UiScale == 1.0`) pixel font size for zoom-invariant virtual keyboard HUD text.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeyboardBaseFont(pub f32);

fn kb_node(node: Node) -> (Node, KeyboardBaseNode) {
    let base = KeyboardBaseNode(node.clone());
    (node, base)
}

fn kb_font(font: Option<Handle<Font>>, size_px: f32) -> (TextFont, KeyboardBaseFont) {
    (
        TextFont {
            font: font.map_or_else(
                bevy::text::FontSource::default,
                bevy::text::FontSource::from,
            ),
            font_size: bevy::text::FontSize::Px(size_px),
            ..default()
        },
        KeyboardBaseFont(size_px),
    )
}

// Keyboard layout constants (sized for comfortable finger/touch targets with zero edge clipping).
pub(super) const KEYBOARD_BOTTOM_OFFSET: f32 = 14.0;
pub const KEYBOARD_WIDTH: f32 = 736.0;
pub(super) const DEFAULT_VIEWPORT_WIDTH: f32 = 1600.0;
pub(super) const KEYBOARD_PADDING: f32 = 10.0;
pub(super) const KEYBOARD_BORDER_WIDTH: f32 = 1.5;
pub(super) const KEYBOARD_BORDER_RADIUS: f32 = 7.0;
/// Global Z-index for `VirtualKeyboardRoot` HUD panel.
pub const KEYBOARD_Z_INDEX: i32 = 120;

const HEADER_OLED_RADIUS: f32 = 5.0;
const HEADER_OLED_PAD_X: f32 = 6.0;
const HEADER_OLED_PAD_Y: f32 = 3.0;
const HEADER_BAR_BG: Color = Color::srgb(0.068, 0.078, 0.102);
const HEADER_BAR_BORDER: Color = Color::srgb(0.18, 0.21, 0.27);
pub(super) const HEADER_PILL_BG: Color = Color::srgb(0.145, 0.168, 0.215);
pub(super) const HEADER_PILL_HOVER_BG: Color = Color::srgb(0.215, 0.245, 0.310);
pub(super) const HEADER_PILL_PRESSED_BG: Color = Color::srgb(0.275, 0.310, 0.388);
const HEADER_PILL_BORDER: Color = Color::srgb(0.245, 0.280, 0.352);

const PAD_SIZE: f32 = 28.0;
const PAD_BORDER_WIDTH: f32 = 1.0;
const PAD_BORDER_RADIUS: f32 = 4.5;
const PAD_LED_WIDTH: f32 = 14.0;
const PAD_LED_HEIGHT: f32 = 2.0;
const PAD_GRID_SIZE: usize = 4;

const KEY_WIDTH: f32 = 54.0;
const KEY_HEIGHT: f32 = 58.0;
const KEY_FONT_SIZE: f32 = 10.0;
const KEY_BORDER_WIDTH: f32 = 1.0;
const KEY_BORDER_RADIUS: f32 = 5.0;
const KEY_NOTE_START_ROW1: usize = 16;
const KEY_NOTE_START_ROW2: usize = 24;

// Piano keybed geometry (15 white natural keys C4..C6 + 10 overhanging black sharp keys).
const PIANO_WELL_BG: Color = Color::srgb(0.065, 0.075, 0.095);
const PIANO_WHITE_KEY_W: f32 = 30.0;
const PIANO_WHITE_KEY_H: f32 = 124.0;
const PIANO_WHITE_KEY_GAP: f32 = 2.0;
const PIANO_WHITE_KEY_STEP: f32 = PIANO_WHITE_KEY_W + PIANO_WHITE_KEY_GAP;
const PIANO_BLACK_KEY_W: f32 = 20.0;
const PIANO_BLACK_KEY_H: f32 = 76.0;
pub(crate) const PIANO_WHITE_NOTE_BASE: usize = 100;
pub(crate) const PIANO_BLACK_NOTE_BASE: usize = 200;

const SECTION_GAP: f32 = 14.0;
const ROW_GAP: f32 = 4.0;
const COL_GAP: f32 = 4.0;
const LABEL_FONT_SIZE: f32 = 10.5;
const HEADER_PILL_HEIGHT_PX: f32 = 22.0;
const HEADER_OCT_BTN_WIDTH: f32 = 24.0;
const HEADER_OCT_TEXT_WIDTH: f32 = 22.0;
const HEADER_HOLD_BTN_WIDTH: f32 = 38.0;
const HEADER_CHORD_BTN_WIDTH: f32 = 44.0;
const HEADER_MODE_BTN_WIDTH: f32 = 44.0;
const HEADER_CLOSE_BTN_WIDTH: f32 = 22.0;
const DEFAULT_BASE_OCTAVE: i32 = 4;

const PAD_KEYCODES: [KeyCode; 16] = [
    KeyCode::F1,
    KeyCode::F2,
    KeyCode::F3,
    KeyCode::F4,
    KeyCode::F5,
    KeyCode::F6,
    KeyCode::F7,
    KeyCode::F8,
    KeyCode::F9,
    KeyCode::F10,
    KeyCode::F11,
    KeyCode::F12,
    KeyCode::F13,
    KeyCode::F14,
    KeyCode::F15,
    KeyCode::F16,
];

const PIANO_WHITE_KEYS: [(&str, KeyCode); 15] = [
    ("C4\nZ", KeyCode::KeyZ),
    ("D4\nX", KeyCode::KeyX),
    ("E4\nC", KeyCode::KeyC),
    ("F4\nV", KeyCode::KeyV),
    ("G4\nB", KeyCode::KeyB),
    ("A4\nN", KeyCode::KeyN),
    ("B4\nM", KeyCode::KeyM),
    ("C5\nQ", KeyCode::KeyQ),
    ("D5\nW", KeyCode::KeyW),
    ("E5\nE", KeyCode::KeyE),
    ("F5\nR", KeyCode::KeyR),
    ("G5\nT", KeyCode::KeyT),
    ("A5\nY", KeyCode::KeyY),
    ("B5\nU", KeyCode::KeyU),
    ("C6\nI", KeyCode::KeyI),
];

/// `(label, KeyCode, preceding_white_key_index)` for the 10 black sharp keys across 2 octaves (`C4..C6`).
const PIANO_BLACK_KEYS: [(&str, KeyCode, usize); 10] = [
    ("C#\nS", KeyCode::KeyS, 0),
    ("D#\nD", KeyCode::KeyD, 1),
    ("F#\nG", KeyCode::KeyG, 3),
    ("G#\nH", KeyCode::KeyH, 4),
    ("A#\nJ", KeyCode::KeyJ, 5),
    ("C#\n2", KeyCode::Digit2, 7),
    ("D#\n3", KeyCode::Digit3, 8),
    ("F#\n5", KeyCode::Digit5, 10),
    ("G#\n6", KeyCode::Digit6, 11),
    ("A#\n7", KeyCode::Digit7, 12),
];

const ROW1_LABELS: [&str; 8] = [
    "C5\nQ", "D5\nW", "E5\nE", "F5\nR", "G5\nT", "A5\nY", "B5\nU", "C6\nI",
];
const ROW2_LABELS: [&str; 8] = [
    "C4\nA", "C#4\nS", "D#4\nD", "F4\nF", "F#4\nG", "G#4\nH", "A#4\nJ", "C5\nK",
];

/// Returns the active glow color for a drum pad based on its row in the 4×4 Drum Pads grid.
const fn pad_accent_color(pad_id: usize) -> Srgba {
    match pad_id / 4 {
        0 => Srgba::new(1.0, 0.31, 0.0, 1.0),
        1 => Srgba::new(0.0, 0.68, 0.42, 1.0),
        2 => Srgba::new(0.12, 0.44, 0.98, 1.0),
        _ => Srgba::new(1.0, 0.48, 0.08, 1.0),
    }
}

/// Matte charcoal bezel border used for unpressed drum pads and grid keys.
pub const KEYBOARD_RESTING_SLATE_BORDER: Color = Color::srgb(0.24, 0.275, 0.345);
/// Machined anodized aluminum outer frame border for `VirtualKeyboardRoot`.
pub const KEYBOARD_ROOT_SLATE_BORDER: Color = Theme::CHASSIS_BORDER;

const DRUM_PAD_REST_BG: Color = Color::srgb(0.118, 0.110, 0.100);
const PIANO_WHITE_REST_BG: Color = Color::srgb(0.980, 0.980, 0.968);
const PIANO_WHITE_REST_BORDER: Color = Color::srgb(0.765, 0.776, 0.755);
const PIANO_BLACK_REST_BG: Color = Color::srgb(0.055, 0.051, 0.047);
const PIANO_BLACK_REST_BORDER: Color = Color::srgb(0.200, 0.184, 0.160);
const PIANO_BLACK_LABEL_INK: Color = Color::srgb(0.84, 0.80, 0.74);
const GRID_NATURAL_REST_BG: Color = Color::srgb(0.145, 0.135, 0.122);
const KEY_ACTIVE_ORANGE: Srgba = Srgba::new(0.961, 0.725, 0.240, 1.0);
const GRID_SHARP_ACTIVE_COBALT: Srgba = Srgba::new(0.353, 0.784, 0.980, 1.0);

/// Returns the resting `(background, border)` colors for a virtual pad, piano key, or grid key.
#[must_use]
pub fn resting_key_colors(key: &VirtualKey) -> (Color, Color) {
    if key.note_index < 16 {
        (DRUM_PAD_REST_BG, KEYBOARD_RESTING_SLATE_BORDER)
    } else if (PIANO_WHITE_NOTE_BASE..PIANO_BLACK_NOTE_BASE).contains(&key.note_index) {
        (PIANO_WHITE_REST_BG, PIANO_WHITE_REST_BORDER)
    } else if key.note_index >= PIANO_BLACK_NOTE_BASE {
        (PIANO_BLACK_REST_BG, PIANO_BLACK_REST_BORDER)
    } else {
        let is_sharp = matches!(key.note_index, 25 | 26 | 28 | 29 | 30);
        if is_sharp {
            (PIANO_BLACK_REST_BG, PIANO_BLACK_REST_BORDER)
        } else {
            (GRID_NATURAL_REST_BG, KEYBOARD_RESTING_SLATE_BORDER)
        }
    }
}

/// Common transform, visibility, and overlay render-layer bundle for keyboard UI entities.
fn overlay_ui_bundle() -> (
    Transform,
    GlobalTransform,
    Visibility,
    bevy::camera::visibility::RenderLayers,
) {
    (
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        bevy::camera::visibility::RenderLayers::layer(1),
    )
}

/// Spawns the 4×4 drum pad grid.
fn spawn_pad_grid(parent: &mut ChildSpawnerCommands) {
    parent
        .spawn((
            kb_node(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(ROW_GAP),
                ..default()
            }),
            PadGridContainer,
            overlay_ui_bundle(),
        ))
        .with_children(|pad_root| {
            for row_idx in 0..PAD_GRID_SIZE {
                pad_root
                    .spawn((
                        kb_node(Node {
                            flex_direction: FlexDirection::Row,
                            column_gap: Val::Px(COL_GAP),
                            ..default()
                        }),
                        overlay_ui_bundle(),
                    ))
                    .with_children(|row| {
                        for col_idx in 0..PAD_GRID_SIZE {
                            let pad_id = (3 - row_idx) * PAD_GRID_SIZE + col_idx;
                            spawn_pad(row, pad_id);
                        }
                    });
            }
        });
}

/// Vector percussion/pad icon for each of the 16 modular performance pads (`F1..=F16`).
const fn pad_icon_kind(pad_id: usize) -> crate::ui::widgets::svg_icons::SvgIconKind {
    use crate::ui::widgets::svg_icons::SvgIconKind;
    match pad_id {
        0 => SvgIconKind::DrumKick,
        1 => SvgIconKind::DrumSnare,
        2 => SvgIconKind::DrumHatClosed,
        3 => SvgIconKind::DrumHatOpen,
        4 => SvgIconKind::DrumClap,
        5 | 11..=13 => SvgIconKind::DrumPerc,
        6..=8 => SvgIconKind::DrumTom,
        9 | 10 => SvgIconKind::DrumCymbal,
        _ => SvgIconKind::DrumFx,
    }
}

/// Spawns a single modular performance pad button with a crisp vector percussion SVG icon and pad number.
fn spawn_pad(parent: &mut ChildSpawnerCommands, pad_id: usize) {
    let key_code = PAD_KEYCODES.get(pad_id).copied().unwrap_or(KeyCode::F1);
    let icon_kind = pad_icon_kind(pad_id);
    let pad_num_label = format!("{}", pad_id + 1);
    let accent = pad_accent_color(pad_id);
    let vkey = VirtualKey {
        key_code,
        note_index: pad_id,
        color: accent,
    };
    let (bg, border) = resting_key_colors(&vkey);
    parent
        .spawn((
            Button,
            kb_node(Node {
                width: Val::Px(PAD_SIZE),
                height: Val::Px(PAD_SIZE),
                position_type: PositionType::Relative,
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(2.0),
                border: UiRect::all(Val::Px(PAD_BORDER_WIDTH)),
                border_radius: BorderRadius::all(Val::Px(PAD_BORDER_RADIUS)),
                ..default()
            }),
            BackgroundColor(bg),
            BorderColor::from(border),
            FixedThemeSurface,
            vkey,
            Interaction::None,
            overlay_ui_bundle(),
        ))
        .with_children(|p| {
            p.spawn((
                kb_node(Node {
                    width: Val::Px(PAD_LED_WIDTH),
                    height: Val::Px(PAD_LED_HEIGHT),
                    border_radius: BorderRadius::all(Val::Px(1.0)),
                    ..default()
                }),
                BackgroundColor(Color::from(accent).with_alpha(0.75)),
                FixedThemeSurface,
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                overlay_ui_bundle(),
            ));
            let svg_ent = crate::ui::widgets::svg_icons::spawn_svg_icon(
                p,
                icon_kind,
                13.5,
                Color::srgb(0.86, 0.90, 0.96),
            );
            p.commands().entity(svg_ent).insert((
                KeyboardBaseNode(Node {
                    width: Val::Px(13.5),
                    height: Val::Px(13.5),
                    flex_shrink: 0.0,
                    ..default()
                }),
                FixedThemeSurface,
                bevy::camera::visibility::RenderLayers::layer(1),
            ));
            p.spawn((
                kb_node(Node {
                    position_type: PositionType::Absolute,
                    right: Val::Px(3.0),
                    bottom: Val::Px(1.5),
                    ..default()
                }),
                Text::new(pad_num_label),
                kb_font(None, 6.8),
                TextColor(Color::srgb(0.52, 0.58, 0.68)),
                FixedThemeSurface,
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                overlay_ui_bundle(),
            ));
        });
}

/// Spawns the 2-octave realistic Piano Keybed (`C4..C6`, 15 white keys + 10 overhanging black keys)
/// over a dark recessed key-well backdrop.
fn spawn_piano_keybed(parent: &mut ChildSpawnerCommands) {
    let total_width = PIANO_WHITE_KEYS.len() as f32 * PIANO_WHITE_KEY_STEP - PIANO_WHITE_KEY_GAP;
    parent
        .spawn((
            kb_node(Node {
                width: Val::Px(total_width),
                height: Val::Px(PIANO_WHITE_KEY_H),
                position_type: PositionType::Relative,
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(PIANO_WHITE_KEY_GAP),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                ..default()
            }),
            BackgroundColor(PIANO_WELL_BG),
            FixedThemeSurface,
            PianoKeybedContainer,
            overlay_ui_bundle(),
        ))
        .with_children(|bed| {
            // 1. Bottom layer: 15 tall ivory-white physical natural keys
            for (idx, &(label, key_code)) in PIANO_WHITE_KEYS.iter().enumerate() {
                let vkey = VirtualKey {
                    key_code,
                    note_index: PIANO_WHITE_NOTE_BASE + idx,
                    color: KEY_ACTIVE_ORANGE,
                };
                let (bg, border) = resting_key_colors(&vkey);
                bed.spawn((
                    Button,
                    kb_node(Node {
                        width: Val::Px(PIANO_WHITE_KEY_W),
                        height: Val::Px(PIANO_WHITE_KEY_H),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::FlexEnd,
                        padding: UiRect::bottom(Val::Px(5.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::new(
                            Val::Px(1.5),
                            Val::Px(1.5),
                            Val::Px(4.0),
                            Val::Px(4.0),
                        ),
                        ..default()
                    }),
                    BackgroundColor(bg),
                    BorderColor::from(border),
                    FixedThemeSurface,
                    vkey,
                    Interaction::None,
                    overlay_ui_bundle(),
                ))
                .with_children(|wk| {
                    let mut label_cmd = wk.spawn((
                        Text::new(label),
                        kb_font(None, 8.0),
                        TextColor(Theme::INK_PRIMARY),
                        FixedLightSurfaceInk,
                        FixedThemeSurface,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                        overlay_ui_bundle(),
                    ));
                    if let Some((pitch_name, octave_offset, key_hint)) =
                        parse_octave_key_label(label)
                    {
                        label_cmd.insert(KeyboardOctaveKeyLabel {
                            pitch_name,
                            octave_offset,
                            key_hint,
                        });
                    }
                });
            }

            // 2. Top overhanging layer: 10 matte-ebony sharp/flat black keys
            for (idx, &(label, key_code, white_idx)) in PIANO_BLACK_KEYS.iter().enumerate() {
                let left_px = (white_idx as f32 + 1.0) * PIANO_WHITE_KEY_STEP
                    - (PIANO_WHITE_KEY_GAP * 0.5)
                    - (PIANO_BLACK_KEY_W * 0.5);
                let vkey = VirtualKey {
                    key_code,
                    note_index: PIANO_BLACK_NOTE_BASE + idx,
                    color: KEY_ACTIVE_ORANGE,
                };
                let (bg, border) = resting_key_colors(&vkey);
                bed.spawn((
                    Button,
                    kb_node(Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(left_px),
                        top: Val::Px(0.0),
                        width: Val::Px(PIANO_BLACK_KEY_W),
                        height: Val::Px(PIANO_BLACK_KEY_H),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::FlexEnd,
                        padding: UiRect::bottom(Val::Px(4.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::new(
                            Val::Px(1.0),
                            Val::Px(1.0),
                            Val::Px(3.5),
                            Val::Px(3.5),
                        ),
                        ..default()
                    }),
                    ZIndex(2),
                    BackgroundColor(bg),
                    BorderColor::from(border),
                    FixedThemeSurface,
                    vkey,
                    Interaction::None,
                    overlay_ui_bundle(),
                ))
                .with_children(|bk| {
                    bk.spawn((
                        Text::new(label),
                        kb_font(None, 7.5),
                        TextColor(PIANO_BLACK_LABEL_INK),
                        FixedThemeSurface,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                        overlay_ui_bundle(),
                    ));
                });
            }
        });
}

/// Spawns a single grid-mode keyboard key button.
fn spawn_key(
    parent: &mut ChildSpawnerCommands,
    label: &'static str,
    key_code: KeyCode,
    note_index: usize,
) {
    let is_sharp = label.contains('#');
    let active_color = if is_sharp {
        GRID_SHARP_ACTIVE_COBALT
    } else {
        KEY_ACTIVE_ORANGE
    };
    let vkey = VirtualKey {
        key_code,
        note_index,
        color: active_color,
    };
    let (bg, border) = resting_key_colors(&vkey);
    parent
        .spawn((
            Button,
            kb_node(Node {
                width: Val::Px(KEY_WIDTH),
                height: Val::Px(KEY_HEIGHT),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(KEY_BORDER_WIDTH)),
                border_radius: BorderRadius::all(Val::Px(KEY_BORDER_RADIUS)),
                ..default()
            }),
            BackgroundColor(bg),
            BorderColor::from(border),
            FixedThemeSurface,
            vkey,
            Interaction::None,
            overlay_ui_bundle(),
        ))
        .with_children(|kn| {
            let mut label_cmd = kn.spawn((
                Text::new(label),
                kb_font(None, KEY_FONT_SIZE),
                TextColor(Color::WHITE),
                FixedThemeSurface,
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                overlay_ui_bundle(),
            ));
            if let Some((pitch_name, octave_offset, key_hint)) = parse_octave_key_label(label) {
                label_cmd.insert(KeyboardOctaveKeyLabel {
                    pitch_name,
                    octave_offset,
                    key_hint,
                });
            }
        });
}

/// Parses static key labels such as `"C4\nZ"` or `"F#4\nG"` into `(pitch, octave_offset, key_hint)`.
fn parse_octave_key_label(label: &'static str) -> Option<(&'static str, i32, &'static str)> {
    let (note_part, key_hint) = label.split_once('\n')?;
    let last_byte = *note_part.as_bytes().last()?;
    if !last_byte.is_ascii_digit() {
        return None;
    }
    let pitch_name = &note_part[..note_part.len() - 1];
    let initial_oct = i32::from(last_byte - b'0');
    Some((pitch_name, initial_oct - DEFAULT_BASE_OCTAVE, key_hint))
}

/// Spawns a row of grid-mode keyboard keys with given labels and starting note.
fn spawn_key_row(
    parent: &mut ChildSpawnerCommands,
    labels: &[&'static str],
    start_key: KeyCode,
    start_note: usize,
) {
    parent
        .spawn((
            kb_node(Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(COL_GAP),
                ..default()
            }),
            overlay_ui_bundle(),
        ))
        .with_children(|row| {
            for (i, label) in labels.iter().enumerate() {
                spawn_key(row, label, guess_keycode(start_key, i), start_note + i);
            }
        });
}

/// Spawns the optional 2×8 isomorphic QWERTY/ASDF grid keys (hidden by default in `Piano` mode).
fn spawn_grid_keybed(parent: &mut ChildSpawnerCommands) {
    parent
        .spawn((
            kb_node(Node {
                display: Display::None,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(ROW_GAP),
                ..default()
            }),
            GridKeybedContainer,
            overlay_ui_bundle(),
        ))
        .with_children(|key_root| {
            spawn_key_row(key_root, &ROW1_LABELS, KeyCode::KeyQ, KEY_NOTE_START_ROW1);
            spawn_key_row(key_root, &ROW2_LABELS, KeyCode::KeyA, KEY_NOTE_START_ROW2);
        });
}

/// Spawns the virtual keyboard widget in the UI.
pub fn spawn_virtual_keyboard(
    mut commands: Commands,
    asset_server: Option<Res<AssetServer>>,
    overlay_camera: Query<Entity, With<crate::ui::editor::OverlayCamera>>,
    window_q: Query<&Window, With<bevy::window::PrimaryWindow>>,
) {
    let Some(overlay_cam) = overlay_camera.iter().next() else {
        warn!("Keyboard spawned before OverlayCamera!");
        return;
    };

    let viewport_width = window_q
        .iter()
        .next()
        .map_or(DEFAULT_VIEWPORT_WIDTH, Window::width);
    let font = asset_server.as_ref().map(|a| a.load(Theme::font_main()));
    let font_mono = asset_server.as_ref().map(|a| a.load(Theme::font_mono()));

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(KEYBOARD_BOTTOM_OFFSET),
                left: Val::Px((viewport_width - KEYBOARD_WIDTH).max(0.0) * 0.5),
                width: Val::Px(KEYBOARD_WIDTH),
                max_width: Val::Px(viewport_width),
                height: Val::Auto,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::all(Val::Px(KEYBOARD_PADDING)),
                border: UiRect::all(Val::Px(KEYBOARD_BORDER_WIDTH)),
                border_radius: BorderRadius::all(Val::Px(KEYBOARD_BORDER_RADIUS)),
                ..default()
            },
            BackgroundColor(Theme::CHASSIS_ALUMINUM),
            BorderColor::from(KEYBOARD_ROOT_SLATE_BORDER),
            VirtualKeyboardRoot,
            VirtualKeyboardMode::Piano,
            bevy::ui::RelativeCursorPosition::default(),
            bevy::ui::FocusPolicy::Block,
            Interaction::default(),
            GlobalZIndex(KEYBOARD_Z_INDEX),
            UiTargetCamera(overlay_cam),
            Transform::default(),
            GlobalTransform::default(),
            bevy::camera::visibility::RenderLayers::layer(1),
            Visibility::Hidden,
        ))
        .with_children(|parent| {
            // Top-edge drag handle for smooth manual sizing on desktop and touch.
            live_controls::spawn_keyboard_resize_handle(parent);

            // Recessed jet-black OLED control strip with wrapping for compact phone screens.
            parent
                .spawn((
                    kb_node(Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::Wrap,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::SpaceBetween,
                        row_gap: Val::Px(3.0),
                        column_gap: Val::Px(4.0),
                        width: Val::Percent(100.0),
                        padding: UiRect::axes(
                            Val::Px(HEADER_OLED_PAD_X),
                            Val::Px(HEADER_OLED_PAD_Y),
                        ),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(HEADER_OLED_RADIUS)),
                        margin: UiRect::bottom(Val::Px(3.0)),
                        ..default()
                    }),
                    BackgroundColor(HEADER_BAR_BG),
                    BorderColor::from(HEADER_BAR_BORDER),
                    FixedThemeSurface,
                    overlay_ui_bundle(),
                ))
                .with_children(|header| {
                    header.spawn((
                        KeyboardHeaderTitleText,
                        Text::new("Drum Pads & Piano"),
                        TextLayout::no_wrap(),
                        kb_font(font.clone(), LABEL_FONT_SIZE),
                        TextColor(Theme::TEXT_PRIMARY),
                        FixedThemeSurface,
                        overlay_ui_bundle(),
                    ));

                    spawn_keyboard_header_controls(header, font_mono.as_ref());
                });

            // Interactive C1..C6 position ribbon to slide up/down the keyboard smoothly.
            live_controls::spawn_keyboard_range_ribbon(parent, font_mono.as_ref());

            parent
                .spawn((
                    kb_node(Node {
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(SECTION_GAP),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        ..default()
                    }),
                    overlay_ui_bundle(),
                ))
                .with_children(|main_layout| {
                    expression_pad::spawn_keyboard_expression_pad(main_layout, font_mono.as_ref());
                    spawn_pad_grid(main_layout);
                    spawn_piano_keybed(main_layout);
                    spawn_grid_keybed(main_layout);
                });
        });
}

struct HeaderPillSpec<'a> {
    width_px: f32,
    label: &'a str,
    text_color: Color,
    hover_pill: bool,
}

/// Spawns a fixed-width monospace pill button inside the virtual keyboard header bar (zero width jitter).
fn spawn_header_pill_button<B: Component, T: Component>(
    row: &mut ChildSpawnerCommands,
    font_mono: Option<&Handle<Font>>,
    spec: HeaderPillSpec<'_>,
    btn_marker: B,
    text_marker: T,
) {
    let mut cmd = row.spawn((
        Button,
        kb_node(Node {
            width: Val::Px(spec.width_px),
            height: Val::Px(HEADER_PILL_HEIGHT_PX),
            flex_shrink: 0.0,
            padding: UiRect::horizontal(Val::Px(4.0)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(4.0)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        }),
        BackgroundColor(HEADER_PILL_BG),
        BorderColor::from(HEADER_PILL_BORDER),
        FixedThemeSurface,
        btn_marker,
        Interaction::None,
        overlay_ui_bundle(),
    ));
    if spec.hover_pill {
        cmd.insert(KeyboardHeaderPill);
    }
    cmd.with_children(|btn| {
        btn.spawn((
            Text::new(spec.label),
            TextLayout::new(Justify::Center, LineBreak::NoWrap).with_no_wrap(),
            kb_font(font_mono.cloned(), 8.5),
            TextColor(spec.text_color),
            FixedThemeSurface,
            text_marker,
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            overlay_ui_bundle(),
        ));
    });
}

/// Spawns the compact single-row `[To: Auto] [⤢] [−] C4 [+] [Hold] [Chord] [Piano] [×]` header strip.
fn spawn_keyboard_header_controls(
    header: &mut ChildSpawnerCommands,
    font_mono: Option<&Handle<Font>>,
) {
    const CLOSE_PILL_HEIGHT_PX: f32 = HEADER_PILL_HEIGHT_PX;
    const CLOSE_PILL_BORDER_PX: f32 = 1.0;
    const CLOSE_PILL_RADIUS_PX: f32 = 4.0;
    const CLOSE_ICON_SIZE_PX: f32 = 10.5;
    let pill_text = Color::srgb(0.88, 0.91, 0.96);
    let sub_text = Color::srgb(0.82, 0.86, 0.93);
    header
        .spawn((
            kb_node(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(3.0),
                row_gap: Val::Px(3.0),
                flex_grow: 1.0,
                ..default()
            }),
            overlay_ui_bundle(),
        ))
        .with_children(|row| {
            live_controls::spawn_target_and_expand_buttons(row, font_mono);
            let down = KeyboardOctaveButton { delta: -1 };
            let up = KeyboardOctaveButton { delta: 1 };
            row.spawn((
                Button,
                down,
                KeyboardHeaderPill,
                kb_node(Node {
                    width: Val::Px(HEADER_OCT_BTN_WIDTH),
                    height: Val::Px(HEADER_PILL_HEIGHT_PX),
                    flex_shrink: 0.0,
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                }),
                BackgroundColor(HEADER_PILL_BG),
                BorderColor::from(HEADER_PILL_BORDER),
                FixedThemeSurface,
                Interaction::None,
                overlay_ui_bundle(),
            ))
            .with_children(|btn| {
                let icon_ent = crate::ui::widgets::svg_icons::spawn_svg_icon(
                    btn,
                    crate::ui::widgets::svg_icons::SvgIconKind::CollapseMinus,
                    9.5,
                    pill_text,
                );
                btn.commands().entity(icon_ent).insert((
                    FixedThemeSurface,
                    KeyboardBaseNode(Node {
                        width: Val::Px(9.5),
                        height: Val::Px(9.5),
                        flex_shrink: 0.0,
                        ..default()
                    }),
                    overlay_ui_bundle(),
                ));
            });
            row.spawn((
                Text::new("C4"),
                TextLayout::new(Justify::Center, LineBreak::NoWrap).with_no_wrap(),
                kb_font(font_mono.cloned(), 9.0),
                kb_node(Node {
                    width: Val::Px(HEADER_OCT_TEXT_WIDTH),
                    flex_shrink: 0.0,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                }),
                TextColor(Theme::TEXT_PRIMARY),
                FixedThemeSurface,
                KeyboardOctaveText,
                overlay_ui_bundle(),
            ));
            row.spawn((
                Button,
                up,
                KeyboardHeaderPill,
                kb_node(Node {
                    width: Val::Px(HEADER_OCT_BTN_WIDTH),
                    height: Val::Px(HEADER_PILL_HEIGHT_PX),
                    flex_shrink: 0.0,
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                }),
                BackgroundColor(HEADER_PILL_BG),
                BorderColor::from(HEADER_PILL_BORDER),
                FixedThemeSurface,
                Interaction::None,
                overlay_ui_bundle(),
            ))
            .with_children(|btn| {
                let icon_ent = crate::ui::widgets::svg_icons::spawn_svg_icon(
                    btn,
                    crate::ui::widgets::svg_icons::SvgIconKind::ExpandPlus,
                    9.5,
                    pill_text,
                );
                btn.commands().entity(icon_ent).insert((
                    FixedThemeSurface,
                    KeyboardBaseNode(Node {
                        width: Val::Px(9.5),
                        height: Val::Px(9.5),
                        flex_shrink: 0.0,
                        ..default()
                    }),
                    overlay_ui_bundle(),
                ));
            });
            spawn_header_pill_button(
                row,
                font_mono,
                HeaderPillSpec {
                    width_px: HEADER_HOLD_BTN_WIDTH,
                    label: "Hold",
                    text_color: sub_text,
                    hover_pill: false,
                },
                KeyboardHoldButton,
                KeyboardHoldText,
            );
            spawn_header_pill_button(
                row,
                font_mono,
                HeaderPillSpec {
                    width_px: HEADER_CHORD_BTN_WIDTH,
                    label: "Chord",
                    text_color: sub_text,
                    hover_pill: false,
                },
                KeyboardChordModeButton,
                KeyboardChordModeText,
            );
            spawn_header_pill_button(
                row,
                font_mono,
                HeaderPillSpec {
                    width_px: HEADER_MODE_BTN_WIDTH,
                    label: "Piano",
                    text_color: Theme::TEXT_PRIMARY,
                    hover_pill: true,
                },
                KeyboardLayoutModeButton,
                KeyboardLayoutModeText,
            );
            row.spawn((
                Button,
                KeyboardCloseButton,
                KeyboardHeaderPill,
                kb_node(Node {
                    width: Val::Px(HEADER_CLOSE_BTN_WIDTH),
                    height: Val::Px(CLOSE_PILL_HEIGHT_PX),
                    border: UiRect::all(Val::Px(CLOSE_PILL_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(CLOSE_PILL_RADIUS_PX)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    flex_shrink: 0.0,
                    ..default()
                }),
                BackgroundColor(HEADER_PILL_BG),
                BorderColor::from(HEADER_PILL_BORDER),
                FixedThemeSurface,
                Interaction::None,
                overlay_ui_bundle(),
            ))
            .with_children(|btn| {
                let icon_ent = crate::ui::widgets::svg_icons::spawn_svg_icon(
                    btn,
                    crate::ui::widgets::svg_icons::SvgIconKind::CloseX,
                    CLOSE_ICON_SIZE_PX,
                    pill_text,
                );
                btn.commands().entity(icon_ent).insert((
                    FixedThemeSurface,
                    KeyboardBaseNode(Node {
                        width: Val::Px(CLOSE_ICON_SIZE_PX),
                        height: Val::Px(CLOSE_ICON_SIZE_PX),
                        flex_shrink: 0.0,
                        ..default()
                    }),
                    overlay_ui_bundle(),
                ));
            });
        });
}

fn guess_keycode(start_row: KeyCode, offset: usize) -> KeyCode {
    let qwerty = [
        KeyCode::KeyQ,
        KeyCode::KeyW,
        KeyCode::KeyE,
        KeyCode::KeyR,
        KeyCode::KeyT,
        KeyCode::KeyY,
        KeyCode::KeyU,
        KeyCode::KeyI,
    ];
    let asdf = [
        KeyCode::KeyA,
        KeyCode::KeyS,
        KeyCode::KeyD,
        KeyCode::KeyF,
        KeyCode::KeyG,
        KeyCode::KeyH,
        KeyCode::KeyJ,
        KeyCode::KeyK,
    ];

    if start_row == KeyCode::KeyQ
        && let Some(&key) = qwerty.get(offset)
    {
        return key;
    }
    if start_row == KeyCode::KeyA
        && let Some(&key) = asdf.get(offset)
    {
        return key;
    }

    KeyCode::Unidentified(bevy::input::keyboard::NativeKeyCode::Unidentified)
}
