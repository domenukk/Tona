//! DAW automation systems bridging generic [`vut::widgets::encoder`] dials to
//! [`crate::widgets::arrangement_timeline`] and [`crate::widgets::automation_curve`].

use bevy::prelude::*;
use vut::{
    Interaction, Modal, VutEnvironment, Widget,
    accessibility::A11yNode,
    focus::FocusManager,
    signals::SignalCommandsExt,
    widgets::{
        UserManipulating,
        encoder::{
            AutomatedEncoder, AutomationRing, CreateAutomationBinding, EncoderBindSignal,
            EncoderDoubleClicked, EncoderDragEnded, EncoderState,
        },
    },
};

use crate::widgets::{
    arrangement_timeline::{
        ArrangementTimelineState, AutomationCanvasMarker, AutomationPointMarker,
        AutomationRecordMode, GhostCablePayload, PlaybackPosition,
    },
    automation_curve::AutomationCurve,
};

const DEFAULT_AUTOMATION_PARAM_NAME: &str = "Unknown";

/// Automatically turns every spawned [`EncoderState`] into a [`GhostCablePayload`] drop target
/// for DAW modulation routing.
pub fn attach_encoder_cable_drop_target(trigger: On<Add<EncoderState>>, mut commands: Commands) {
    let widget_entity = trigger.entity;
    let mut cmd = commands.entity(widget_entity);
    vut::drag_drop::make_entity_drop_target::<GhostCablePayload>(&mut cmd);
    cmd.observe(
        move |drop_ev: On<vut::drag_drop::OnDrop<GhostCablePayload>>, mut commands: Commands| {
            commands.trigger(CreateAutomationBinding {
                track_index: drop_ev.payload.track_index,
                target_entity: widget_entity,
                param_name: drop_ev
                    .payload
                    .param_name
                    .clone()
                    .unwrap_or_else(|| DEFAULT_AUTOMATION_PARAM_NAME.to_owned()),
                amount: 1.0,
            });
        },
    );
}

const AUTOMATION_DEFAULT_COLOR: Color = Color::srgb(0.2, 0.6, 0.8);
const AUTOMATION_RING_BASE_WIDTH_PX: f32 = 2.0;
const AUTOMATION_RING_DEPTH_SCALE_PX: f32 = 3.0;
const TIMELINE_PIXELS_PER_BEAT: f32 = 100.0;
const MOTORIZED_UPDATE_EPSILON: f32 = 1e-4;
const RECORDED_POINT_SIZE_PX: f32 = 6.0;
const RECORDED_POINT_HALF_PX: f32 = 3.0;

#[inline]
const fn ordered_bounds(min: f32, max: f32) -> (f32, f32) {
    let a = if min.is_finite() { min } else { 0.0 };
    let b = if max.is_finite() { max } else { 1.0 };
    if a <= b { (a, b) } else { (b, a) }
}

#[inline]
const fn safe_inv_scale(computed: &ComputedNode) -> f32 {
    let inv = computed.inverse_scale_factor();
    if inv.is_finite() && inv > f32::EPSILON {
        inv
    } else {
        1.0
    }
}

/// Observer attaching [`AutomatedEncoder`] metadata when a modulation cable is bound.
pub fn handle_create_automation_binding(
    trigger: On<CreateAutomationBinding>,
    mut commands: Commands,
    query: Query<&EncoderState>,
) {
    let event = trigger.event();
    if query.get(event.target_entity).is_ok() {
        let safe_amount = if event.amount.is_finite() {
            event.amount
        } else {
            1.0
        };
        commands
            .entity(event.target_entity)
            .insert(AutomatedEncoder {
                color: AUTOMATION_DEFAULT_COLOR,
                track_index: event.track_index,
                param_name: event.param_name.clone(),
                amount: safe_amount,
            });
    }
}

type EncoderTouchRevertQueryData<'a> = (
    &'a mut EncoderState,
    Option<&'a mut A11yNode>,
    Option<&'a AutomatedEncoder>,
    Option<&'a EncoderBindSignal>,
);

/// Reverts an automated encoder on drag-end when its track is in Touch record mode.
pub fn handle_encoder_touch_automation_revert(
    trigger: On<EncoderDragEnded>,
    mut query: Query<EncoderTouchRevertQueryData>,
    timeline_q: Query<&ArrangementTimelineState>,
    mut commands: Commands,
) {
    let ev = trigger.event();
    if let Ok((mut state, a11y_opt, Some(aut), bind_sig)) = query.get_mut(ev.target)
        && let Some(timeline) = timeline_q.iter().next()
        && let Some(track_meta) = timeline.tracks.get(aut.track_index)
        && track_meta.automation_mode == AutomationRecordMode::Touch
        && ev.value_at_start.is_finite()
    {
        let restored = ev.value_at_start;
        if state.as_ref().current != restored {
            state.current = restored;
        }
        if let Some(mut a11y) = a11y_opt {
            a11y.value_now = Some(restored);
        }
        if let Some(sig) = bind_sig {
            commands.set_signal(sig.0, restored);
        }
    }
}

/// Opens an [`AutomationCurve`] popover modal when an automated encoder is double-clicked.
pub fn handle_encoder_double_click_curve_modal(
    trigger: On<EncoderDoubleClicked>,
    automated_q: Query<&AutomatedEncoder>,
    mut commands: Commands,
) {
    if automated_q.get(trigger.event().target).is_ok() {
        let env = VutEnvironment::default();
        commands
            .spawn((
                Node::default(),
                Transform::default(),
                GlobalTransform::default(),
            ))
            .with_children(|p| {
                Modal::new()
                    .show(true)
                    .children(AutomationCurve::new())
                    .spawn(p, &env);
            });
    }
}

/// Updates [`AutomationRing`] border color and thickness only when changed.
pub fn update_automation_ring(
    encoder_q: Query<(&Children, Option<&AutomatedEncoder>), With<EncoderState>>,
    mut ring_q: Query<(&mut BorderColor, &mut Node), With<AutomationRing>>,
) {
    for (children, automated) in &encoder_q {
        let (expected_border, expected_rect) = if let Some(aut) = automated {
            let depth = if aut.amount.is_finite() {
                aut.amount.abs()
            } else {
                0.0
            };
            let width = AUTOMATION_RING_BASE_WIDTH_PX + depth * AUTOMATION_RING_DEPTH_SCALE_PX;
            (BorderColor::all(aut.color), UiRect::all(Val::Px(width)))
        } else {
            (
                BorderColor::all(Color::NONE),
                UiRect::all(Val::Px(AUTOMATION_RING_BASE_WIDTH_PX)),
            )
        };

        for child in children {
            if let Ok((mut border, mut node)) = ring_q.get_mut(*child) {
                if *border.as_ref() != expected_border {
                    *border = expected_border;
                }
                if node.as_ref().border != expected_rect {
                    node.border = expected_rect;
                }
            }
        }
    }
}

type MotorizedEncoderQueryData<'a> = (
    &'a AutomatedEncoder,
    &'a mut EncoderState,
    Option<&'a EncoderBindSignal>,
    &'a Interaction,
    Option<&'a UserManipulating>,
);

type AutomationCanvasQueryData<'a> = (
    &'a AutomationCanvasMarker,
    &'a Children,
    &'a ComputedNode,
    &'a Node,
);

const fn resolve_canvas_logical_height(computed_node: &ComputedNode, node: &Node) -> f32 {
    let physical_y = computed_node.size().y;
    if physical_y.is_finite() && physical_y > 0.0 {
        (physical_y * safe_inv_scale(computed_node)).max(f32::EPSILON)
    } else if let Val::Px(h) = node.height
        && h.is_finite()
        && h > 0.0
    {
        h
    } else {
        1.0
    }
}

/// Drives automated encoders from timeline automation curves when not being dragged.
pub fn update_motorized_encoders(
    mut encoder_q: Query<MotorizedEncoderQueryData>,
    timeline_q: Query<(&ArrangementTimelineState, &PlaybackPosition)>,
    canvas_q: Query<AutomationCanvasQueryData>,
    point_q: Query<&Node, With<AutomationPointMarker>>,
    mut commands: Commands,
) {
    for (timeline_state, playback_pos) in &timeline_q {
        let current_time = playback_pos.0;
        if !current_time.is_finite() {
            continue;
        }
        let current_x = (current_time as f32) * TIMELINE_PIXELS_PER_BEAT;
        if !current_x.is_finite() {
            continue;
        }

        for (automated, mut state, bind_signal, interaction, user_manip) in &mut encoder_q {
            if user_manip.is_some() {
                continue;
            }
            let Some(track_meta) = timeline_state.tracks.get(automated.track_index) else {
                continue;
            };
            let should_record = track_meta.is_automation_armed
                && match track_meta.automation_mode {
                    AutomationRecordMode::Write => true,
                    AutomationRecordMode::Touch | AutomationRecordMode::Latch => {
                        *interaction == Interaction::Pressed
                    }
                    AutomationRecordMode::Read => false,
                };
            if should_record {
                continue;
            }

            for (canvas, children, computed_node, node) in &canvas_q {
                if canvas.track_index != automated.track_index {
                    continue;
                }
                let canvas_height = resolve_canvas_logical_height(computed_node, node);
                let mut points = Vec::new();
                for child in children {
                    if let Ok(pt_node) = point_q.get(*child)
                        && let (Val::Px(x), Val::Px(y)) = (pt_node.left, pt_node.top)
                        && x.is_finite()
                        && y.is_finite()
                    {
                        points.push(Vec2::new(x, y));
                    }
                }
                if points.is_empty() {
                    continue;
                }
                points.sort_by(|a, b| a.x.total_cmp(&b.x));
                let mut prev_point = points[0];
                let mut next_point = points[points.len() - 1];
                if current_x <= prev_point.x {
                    next_point = prev_point;
                } else if current_x >= next_point.x {
                    prev_point = next_point;
                } else {
                    for window in points.windows(2) {
                        if window[0].x <= current_x && window[1].x >= current_x {
                            prev_point = window[0];
                            next_point = window[1];
                            break;
                        }
                    }
                }
                let span_x = next_point.x - prev_point.x;
                let current_y = if span_x.abs() <= f32::EPSILON {
                    prev_point.y
                } else {
                    let t = ((current_x - prev_point.x) / span_x).clamp(0.0, 1.0);
                    prev_point.y + t * (next_point.y - prev_point.y)
                };
                let normalized_value = (1.0 - (current_y / canvas_height)).clamp(0.0, 1.0);
                let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
                let new_val = (lo + normalized_value * (hi - lo)).clamp(lo, hi);
                if !state.as_ref().current.is_finite()
                    || (state.as_ref().current - new_val).abs() > MOTORIZED_UPDATE_EPSILON
                {
                    state.current = new_val;
                    if let Some(bind) = bind_signal {
                        commands.set_signal(bind.0, new_val);
                    }
                }
            }
        }
    }
}

/// Records automation points during armed Write/Touch/Latch playback.
pub fn record_automation(
    timeline_q: Query<(&ArrangementTimelineState, &PlaybackPosition)>,
    encoder_q: Query<(&AutomatedEncoder, &EncoderState, &Interaction)>,
    canvas_q: Query<(&AutomationCanvasMarker, Entity, &ComputedNode)>,
    mut commands: Commands,
) {
    for (timeline_state, playback_pos) in &timeline_q {
        let current_time = playback_pos.0;
        if !current_time.is_finite() {
            continue;
        }
        let current_x = (current_time as f32) * TIMELINE_PIXELS_PER_BEAT;
        if !current_x.is_finite() {
            continue;
        }
        for (automated, encoder_state, interaction) in &encoder_q {
            let Some(track_meta) = timeline_state.tracks.get(automated.track_index) else {
                continue;
            };
            if !track_meta.is_automation_armed {
                continue;
            }
            let should_record = match track_meta.automation_mode {
                AutomationRecordMode::Read => false,
                AutomationRecordMode::Write => true,
                AutomationRecordMode::Touch | AutomationRecordMode::Latch => {
                    *interaction == Interaction::Pressed
                }
            };
            if !should_record {
                continue;
            }
            let (lo, hi) = ordered_bounds(encoder_state.min, encoder_state.max);
            let range = hi - lo;
            let safe_cur = if encoder_state.current.is_finite() {
                encoder_state.current.clamp(lo, hi)
            } else {
                lo
            };
            let normalized_value = if range > f32::EPSILON {
                ((safe_cur - lo) / range).clamp(0.0, 1.0)
            } else {
                0.0
            };
            for (canvas, canvas_entity, computed_node) in &canvas_q {
                if canvas.track_index != automated.track_index {
                    continue;
                }
                let canvas_height =
                    (computed_node.size().y * safe_inv_scale(computed_node)).max(0.0);
                let current_y = (1.0 - normalized_value) * canvas_height;
                commands.entity(canvas_entity).with_children(|parent| {
                    parent
                        .spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(current_x),
                                top: Val::Px(current_y),
                                width: Val::Px(RECORDED_POINT_SIZE_PX),
                                height: Val::Px(RECORDED_POINT_SIZE_PX),
                                border_radius: BorderRadius::all(Val::Px(RECORDED_POINT_HALF_PX)),
                                margin: UiRect {
                                    left: Val::Px(-RECORDED_POINT_HALF_PX),
                                    top: Val::Px(-RECORDED_POINT_HALF_PX),
                                    ..default()
                                },
                                ..default()
                            },
                            BackgroundColor(Color::WHITE),
                            Interaction::default(),
                            AutomationPointMarker,
                            Transform::default(),
                            GlobalTransform::default(),
                        ))
                        .observe(
                            move |trigger: On<PointerDrag>, mut query: Query<&mut Node>| {
                                if !trigger.delta.is_finite() || trigger.delta == Vec2::ZERO {
                                    return;
                                }
                                if let Ok(mut node) = query.get_mut(trigger.entity) {
                                    if let Val::Px(ref mut x) = node.left {
                                        *x += trigger.delta.x;
                                    }
                                    if let Val::Px(ref mut y) = node.top {
                                        *y += trigger.delta.y;
                                    }
                                }
                            },
                        );
                });
            }
        }
    }
}

/// Handles keyboard `Space`/`Enter` activation on focused `ArcadeRecordButton` widgets.
pub fn handle_arcade_record_keyboard(
    focus_manager: Option<Res<FocusManager>>,
    keyboard: Option<Res<ButtonInput<KeyCode>>>,
    mut arcade: crate::widgets::arcade_record_button::ArcadeRecordKbParams<'_, '_>,
    mut commands: Commands,
) {
    let Some(kb) = keyboard.as_deref() else {
        return;
    };
    if !kb.any_just_pressed([KeyCode::Space, KeyCode::Enter, KeyCode::NumpadEnter]) {
        return;
    }
    let Some(focused) = focus_manager.as_deref().and_then(|fm| fm.focused_entity) else {
        return;
    };
    let _activated = arcade.activate_focused(focused, &mut commands);
}
