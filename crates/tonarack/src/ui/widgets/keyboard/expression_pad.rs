//! Live 2D `Bend × Mod` touch/mouse expression pad for [`super::VirtualKeyboardRoot`].
//!
//! - Horizontal (`X`: `-1.0 .. +1.0`): real-time `MidiEvent::PitchBend` with smooth spring-back to
//!   center (`0.0`) when released.
//! - Vertical (`Y`: `0.0 .. 1.0`): real-time `MidiEvent::ControlChange` (`CC1` Mod Wheel) +
//!   `MidiEvent::ChannelPressure` routed through the modular `KeyboardMidiMap` target pipeline.

use audio_engine::events::{MidiEvent, TimedMidiEvent};
use bevy::{prelude::*, ui::UiGlobalTransform, window::PrimaryWindow};
use vut::{Button, Interaction};

use super::{
    KEYBOARD_PORTRAIT_MAX_W_PX, VirtualKeyboardRoot, kb_font, kb_node,
    live_controls::{KeyboardDropdownQuery, KeyboardModalBlockFilter},
    overlay_ui_bundle,
};
use crate::{
    audio::{
        backend::{AudioBackend, AudioCommand},
        graph::NodeId,
    },
    core::state::TonaRackState,
    modules::keyboard_input::logic::{KeyboardMidiMap, resolve_steered_keyboard_midi_targets},
    ui::{theme::FixedThemeSurface, widgets::Selected},
};

const EXPR_PAD_WIDE_W_PX: f32 = 66.0;
const EXPR_PAD_WIDE_H_PX: f32 = 122.0;
const EXPR_PAD_PORTRAIT_W_PX: f32 = 44.0;
const EXPR_PAD_PORTRAIT_H_PX: f32 = 148.0;
const EXPR_PUCK_SIZE_PX: f32 = 13.0;
const EXPR_SPRING_RATE: f32 = 18.0;
const EXPR_EPS: f32 = 0.004;
const EXPR_BG: Color = Color::srgb(0.055, 0.065, 0.088);
const EXPR_BORDER: Color = Color::srgb(0.20, 0.24, 0.31);
const EXPR_AXIS_COLOR: Color = Color::srgba(0.66, 0.75, 0.88, 0.16);
const EXPR_PUCK_IDLE: Color = Color::srgb(0.76, 0.52, 0.18);
const EXPR_PUCK_ACTIVE: Color = Color::srgb(0.96, 0.74, 0.30);
const EXPR_LABEL_COLOR: Color = Color::srgb(0.62, 0.68, 0.78);
const EXPR_IDLE_LABEL_WIDE: &str = "XY";
const EXPR_IDLE_LABEL_PORTRAIT: &str = "XY";

/// Marker and live state for the `Bend × Mod` 2D touch expression surface on `VirtualKeyboardRoot`.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeyboardExpressionPad {
    /// Current pitch bend in `[-1.0, +1.0]` (springs back to `0.0` on release).
    pub pitch_bend: f32,
    /// Current modulation wheel depth in `[0.0, 1.0]`.
    pub mod_wheel: f32,
    /// True while a finger or mouse drag is actively holding the pad.
    pub active: bool,
    last_sent_bend: f32,
    last_sent_mod: f32,
}

impl Default for KeyboardExpressionPad {
    fn default() -> Self {
        Self {
            pitch_bend: 0.0,
            mod_wheel: 0.25,
            active: false,
            last_sent_bend: 0.0,
            last_sent_mod: 0.25,
        }
    }
}

/// Draggable glowing puck inside [`KeyboardExpressionPad`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct KeyboardExpressionPuck;

/// Live micro-readout (`"BEND · MOD"`) inside [`KeyboardExpressionPad`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct KeyboardExpressionReadout;

/// Spawns the `Bend × Mod` expression pad inside the keyboard performance deck.
pub(super) fn spawn_keyboard_expression_pad(
    parent: &mut ChildSpawnerCommands,
    font_mono: Option<&Handle<Font>>,
) {
    parent
        .spawn((
            Button,
            KeyboardExpressionPad::default(),
            kb_node(Node {
                width: Val::Px(EXPR_PAD_WIDE_W_PX),
                height: Val::Px(EXPR_PAD_WIDE_H_PX),
                position_type: PositionType::Relative,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(5.0)),
                overflow: Overflow::clip(),
                flex_shrink: 0.0,
                ..default()
            }),
            BackgroundColor(EXPR_BG),
            BorderColor::from(EXPR_BORDER),
            FixedThemeSurface,
            Interaction::None,
            overlay_ui_bundle(),
        ))
        .with_children(|pad| {
            // Vertical center 0-pitch-bend reference line
            pad.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(50.0),
                    top: Val::Px(0.0),
                    width: Val::Px(1.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                BackgroundColor(EXPR_AXIS_COLOR),
                FixedThemeSurface,
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                overlay_ui_bundle(),
            ));
            // Horizontal center modulation reference line
            pad.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Percent(50.0),
                    width: Val::Percent(100.0),
                    height: Val::Px(1.0),
                    ..default()
                },
                BackgroundColor(EXPR_AXIS_COLOR),
                FixedThemeSurface,
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                overlay_ui_bundle(),
            ));
            // Top micro-caption centered across full pad width so narrow portrait never clips
            pad.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(2.5),
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                overlay_ui_bundle(),
            ))
            .with_children(|hdr| {
                hdr.spawn((
                    KeyboardExpressionReadout,
                    Node {
                        width: Val::Auto,
                        flex_shrink: 0.0,
                        ..default()
                    },
                    Text::new(EXPR_IDLE_LABEL_WIDE),
                    TextLayout::no_wrap(),
                    kb_font(font_mono.cloned(), 8.5),
                    TextColor(EXPR_LABEL_COLOR),
                    FixedThemeSurface,
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    overlay_ui_bundle(),
                ));
            });
            // Spring-centered warm-amber expression puck
            pad.spawn((
                KeyboardExpressionPuck,
                kb_node(Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(50.0),
                    top: Val::Percent(75.0),
                    width: Val::Px(EXPR_PUCK_SIZE_PX),
                    height: Val::Px(EXPR_PUCK_SIZE_PX),
                    margin: UiRect {
                        left: Val::Px(-EXPR_PUCK_SIZE_PX * 0.5),
                        top: Val::Px(-EXPR_PUCK_SIZE_PX * 0.5),
                        ..default()
                    },
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Percent(50.0)),
                    ..default()
                }),
                BackgroundColor(EXPR_PUCK_IDLE),
                BorderColor::from(Color::WHITE),
                FixedThemeSurface,
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                overlay_ui_bundle(),
            ));
        });
}

type ExprRootQuery<'w, 's> = Query<'w, 's, &'static Visibility, With<VirtualKeyboardRoot>>;

type ExprPadQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut KeyboardExpressionPad,
        &'static mut Node,
        &'static Interaction,
        Option<&'static UiGlobalTransform>,
        Option<&'static ComputedNode>,
    ),
    Without<KeyboardExpressionPuck>,
>;

type ExprPuckQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Node, &'static mut BackgroundColor),
    (With<KeyboardExpressionPuck>, Without<KeyboardExpressionPad>),
>;

type ExprOverlayBlock<'w, 's> = (
    Option<Res<'w, crate::ui::context_menu::ContextMenuState>>,
    Query<'w, 's, (), KeyboardModalBlockFilter>,
    KeyboardDropdownQuery<'w, 's>,
);

type ExprInputRefs<'w, 's> = (
    Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    Option<Res<'w, UiScale>>,
    Option<Res<'w, ButtonInput<MouseButton>>>,
    Option<Res<'w, Touches>>,
    Option<Res<'w, Time>>,
    ExprOverlayBlock<'w, 's>,
);

type ExprMidiTargets<'w, 's> = (
    Option<Res<'w, KeyboardMidiMap>>,
    Option<Res<'w, TonaRackState>>,
    Query<'w, 's, &'static NodeId, With<Selected>>,
    Option<Res<'w, AudioBackend>>,
);

const MIN_EXPR_UI_SCALE: f32 = 0.20;
const MAX_EXPR_UI_SCALE: f32 = 5.0;

/// Updates the `Bend × Mod` expression pad, springs pitch bend to center on release, and
/// dispatches real-time `PitchBend` + `CC1` + `ChannelPressure` MIDI events.
pub fn handle_keyboard_expression_pad(
    root_q: ExprRootQuery,
    mut pad_q: ExprPadQuery,
    mut puck_q: ExprPuckQuery,
    mut readout_q: Query<&mut Text, With<KeyboardExpressionReadout>>,
    (window_q, ui_scale, mouse_btn, touches, time, (ctx_menu_state, modal_q, dropdown_q)): ExprInputRefs,
    (midi_map, state, selected_q, backend): ExprMidiTargets,
) {
    let Some(vis) = root_q.iter().next() else {
        return;
    };
    if *vis != Visibility::Visible {
        return;
    }

    let inv_scale = 1.0
        / ui_scale
            .as_deref()
            .map_or(1.0, |s| s.0.clamp(MIN_EXPR_UI_SCALE, MAX_EXPR_UI_SCALE));
    let primary_win = window_q.iter().next();
    let viewport_w = primary_win.map_or(1600.0, Window::width);
    let scale_factor = primary_win.map_or(1.0, Window::scale_factor).max(0.01);
    let is_portrait = viewport_w > 0.0 && viewport_w < KEYBOARD_PORTRAIT_MAX_W_PX;
    let dt = time
        .as_deref()
        .map_or(1.0 / 60.0, Time::delta_secs)
        .clamp(0.0, 0.25);

    let mouse_pressed = mouse_btn
        .as_deref()
        .is_some_and(|m| m.pressed(MouseButton::Left));
    let mouse_just = mouse_btn
        .as_deref()
        .is_some_and(|m| m.just_pressed(MouseButton::Left));
    let touch_just = touches.as_deref().is_some_and(Touches::any_just_pressed);
    let active_touch = touches.as_deref().and_then(|t| t.iter().next());
    let held = mouse_pressed || active_touch.is_some();
    let just_pressed = mouse_just || touch_just;
    let ptr_opt: Option<Vec2> = active_touch
        .map(bevy::input::touch::Touch::position)
        .or_else(|| primary_win.and_then(Window::cursor_position));
    let modal_blocked = ctx_menu_state.as_deref().is_some_and(|s| s.is_open)
        || !modal_q.is_empty()
        || dropdown_q.iter().any(|n| n.display != Display::None);

    for (mut pad, mut pad_node, inter, ugt_opt, comp_opt) in &mut pad_q {
        // Left-thumb vertical expression pad (`44px` wide on portrait, `66px` on wide), zoom-invariant.
        let (want_w, want_h) = if is_portrait {
            (
                Val::Px(EXPR_PAD_PORTRAIT_W_PX * inv_scale),
                Val::Px(EXPR_PAD_PORTRAIT_H_PX * inv_scale),
            )
        } else {
            (
                Val::Px(EXPR_PAD_WIDE_W_PX * inv_scale),
                Val::Px(EXPR_PAD_WIDE_H_PX * inv_scale),
            )
        };
        if pad_node.width != want_w || pad_node.min_width != want_w || pad_node.height != want_h {
            pad_node.width = want_w;
            pad_node.min_width = want_w;
            pad_node.height = want_h;
        }

        if modal_blocked {
            pad.active = false;
        } else {
            let direct_hit = just_pressed
                && ptr_opt
                    .zip(ugt_opt)
                    .zip(comp_opt)
                    .is_some_and(|((p, ugt), comp)| {
                        let sz = comp.size() / scale_factor;
                        let center = ugt.translation / scale_factor;
                        (p.x - center.x).abs() <= sz.x * 0.5 && (p.y - center.y).abs() <= sz.y * 0.5
                    });
            if *inter == Interaction::Pressed || direct_hit {
                pad.active = true;
            }
            if pad.active {
                if held {
                    if let (Some(p), Some(ugt), Some(comp)) = (ptr_opt, ugt_opt, comp_opt) {
                        let sz = (comp.size() / scale_factor).max(Vec2::splat(8.0));
                        let left_top = (ugt.translation / scale_factor) - sz * 0.5;
                        let u = ((p.x - left_top.x) / sz.x).clamp(0.0, 1.0);
                        let v = (1.0 - (p.y - left_top.y) / sz.y).clamp(0.0, 1.0);
                        pad.pitch_bend = (u * 2.0 - 1.0).clamp(-1.0, 1.0);
                        pad.mod_wheel = v;
                    }
                } else {
                    pad.active = false;
                }
            }
        }

        if !pad.active && pad.pitch_bend.abs() > 1e-4 {
            let decay = (-EXPR_SPRING_RATE * dt).exp();
            pad.pitch_bend *= decay;
            if pad.pitch_bend.abs() < 0.003 {
                pad.pitch_bend = 0.0;
            }
        }

        let bend_changed = (pad.pitch_bend - pad.last_sent_bend).abs() > EXPR_EPS
            || (pad.pitch_bend == 0.0 && pad.last_sent_bend != 0.0);
        let mod_changed = (pad.mod_wheel - pad.last_sent_mod).abs() > EXPR_EPS;
        if (bend_changed || mod_changed)
            && let (Some(map), Some(st), Some(be)) =
                (midi_map.as_deref(), state.as_deref(), backend.as_deref())
        {
            let selected_ids: Vec<audio_engine::NodeId> = selected_q
                .iter()
                .map(|n| audio_engine::NodeId::from(*n))
                .collect();
            let targets =
                resolve_steered_keyboard_midi_targets(st, false, map.target_mode, &selected_ids);
            let mut events = Vec::with_capacity(3);
            if bend_changed {
                events.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::PitchBend {
                        channel: 0,
                        value: pad.pitch_bend,
                    },
                });
            }
            if mod_changed {
                events.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ControlChange {
                        channel: 0,
                        controller: 1,
                        value: pad.mod_wheel,
                    },
                });
                events.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ChannelPressure {
                        channel: 0,
                        pressure: pad.mod_wheel,
                    },
                });
            }
            for nid in targets {
                if let Err(err) = be
                    .command_sender
                    .send(AudioCommand::inject_midi_inline(nid, &events))
                {
                    warn!("Failed sending expression MIDI to {nid:?}: {err:?}");
                }
            }
            pad.last_sent_bend = pad.pitch_bend;
            pad.last_sent_mod = pad.mod_wheel;
        }

        let puck_left = Val::Percent(f32::midpoint(pad.pitch_bend, 1.0).clamp(0.06, 0.94) * 100.0);
        let puck_top = Val::Percent((1.0 - pad.mod_wheel).clamp(0.10, 0.90) * 100.0);
        let puck_col = if pad.active {
            EXPR_PUCK_ACTIVE
        } else {
            EXPR_PUCK_IDLE
        };
        for (mut pnode, mut pbg) in &mut puck_q {
            if pnode.left != puck_left {
                pnode.left = puck_left;
            }
            if pnode.top != puck_top {
                pnode.top = puck_top;
            }
            if pbg.0 != puck_col {
                pbg.0 = puck_col;
            }
        }

        let want_lbl = if pad.active {
            if is_portrait {
                format!("{:>2.0}%", pad.mod_wheel * 100.0)
            } else {
                format!("{:+.1}·{:>2.0}%", pad.pitch_bend, pad.mod_wheel * 100.0)
            }
        } else if is_portrait {
            EXPR_IDLE_LABEL_PORTRAIT.to_string()
        } else {
            EXPR_IDLE_LABEL_WIDE.to_string()
        };
        for mut txt in &mut readout_q {
            if txt.0 != want_lbl {
                txt.0.clone_from(&want_lbl);
            }
        }
    }
}
