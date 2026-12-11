//! 4×4 modular drum-pad grid (`F1..=F16`) with vector percussion SVG icons.

use bevy::prelude::*;
use vut::{Button, Interaction};

use super::{
    COL_GAP, KeyboardBaseNode, PadGridContainer, ROW_GAP, VirtualKey, kb_font, kb_node,
    overlay_ui_bundle, resting_key_colors,
};
use crate::ui::{
    theme::FixedThemeSurface,
    widgets::svg_icons::{SvgIconKind, spawn_svg_icon},
};

pub(super) const PAD_SIZE: f32 = 28.0;
const PAD_BORDER_WIDTH: f32 = 1.0;
const PAD_BORDER_RADIUS: f32 = 4.5;
const PAD_LED_WIDTH: f32 = 14.0;
const PAD_LED_HEIGHT: f32 = 2.0;
const PAD_GRID_SIZE: usize = 4;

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

/// Returns the active glow color for a drum pad based on its row in the 4×4 Drum Pads grid.
const fn pad_accent_color(pad_id: usize) -> Srgba {
    match pad_id / 4 {
        0 => Srgba::new(1.0, 0.31, 0.0, 1.0),
        1 => Srgba::new(0.0, 0.68, 0.42, 1.0),
        2 => Srgba::new(0.12, 0.44, 0.98, 1.0),
        _ => Srgba::new(1.0, 0.48, 0.08, 1.0),
    }
}

/// Vector percussion/pad icon for each of the 16 modular performance pads (`F1..=F16`).
const fn pad_icon_kind(pad_id: usize) -> SvgIconKind {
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

/// Spawns the 4×4 drum pad grid.
pub(super) fn spawn_pad_grid(parent: &mut ChildSpawnerCommands) {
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
            let svg_ent = spawn_svg_icon(p, icon_kind, 13.5, Color::srgb(0.86, 0.90, 0.96));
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
