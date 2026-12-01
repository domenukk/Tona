//! Transport-bar control visuals and interactive groove/swing knob handling.

use std::fmt::Write as _;

use audio_engine::{data_model::SequencerState, modules::sequencer::SequencerCommand};
use bevy::prelude::*;
use vut::Interaction;

use super::{DEFAULT_GRID_STEP_COUNT, MAX_ANCESTOR_DEPTH, resolve_sequencer_track_index};
use crate::{
    audio::{
        backend::{AudioBackend, AudioCommand},
        graph::{GraphMessage, NodeId},
    },
    modules::universal_sequencer::{
        BpmInputBuffer, BpmValueLabel, SequencerBpmDisplay, SequencerGridSettings,
        SequencerLengthButton, SequencerPatternButton, SequencerTrackButton, SequencerUIState,
        SequencerViewMode, SequencerViewModeButton,
        components::{GrooveInteractionState, SequencerGrooveKnob, SequencerGrooveValueLabel},
        find_sequencer_node_id,
    },
    ui::{theme::Theme, widgets::knob::Knob},
};

/// Pixels of drag movement mapping to full `[0.0, 1.0]` groove sweep (`0.006` per px).
const GROOVE_DRAG_SENSITIVITY: f32 = 0.006;
/// Drag distance threshold (in px) distinguishing a quick click step from a continuous drag.
const GROOVE_CLICK_THRESHOLD_PX: f32 = 2.0;
/// Groove increment applied when single-clicking the groove knob (`0% -> 25% -> 50% -> 75% -> 0%`).
const GROOVE_CLICK_STEP: f32 = 0.25;
/// Wrap threshold returning a clicked groove knob back to `0.0`.
const GROOVE_CLICK_WRAP_LIMIT: f32 = 0.875;
/// Minimum mouse motion delta processed during a groove knob drag.
const MIN_GROOVE_MOTION_PX: f32 = 0.01;
/// Epsilon for detecting active non-zero groove values.
const GROOVE_ACTIVE_EPSILON: f32 = 0.005;
/// Percent multiplier for formatting groove readout (`0%..100%`).
const PERCENT_MULTIPLIER: f32 = 100.0;

/// Updates mode-selector button backgrounds when `SequencerUIState` changes.
pub fn update_view_mode_button_visuals(
    mut query: Query<(&SequencerViewModeButton, &mut BackgroundColor, &ChildOf)>,
    q_ui_state: Query<&SequencerUIState>,
    q_changed_ui: Query<(), Changed<SequencerUIState>>,
    q_added_btn: Query<(), Added<SequencerViewModeButton>>,
    q_parent: Query<&ChildOf>,
) {
    if q_changed_ui.is_empty() && q_added_btn.is_empty() {
        return;
    }
    for (button, mut bg, parent_entity) in &mut query {
        let mut current = parent_entity.0;
        let mut active_mode = SequencerViewMode::Gate;

        for _ in 0..MAX_ANCESTOR_DEPTH {
            if let Ok(ui_state) = q_ui_state.get(current) {
                active_mode = ui_state.view_mode;
                break;
            }
            if let Ok(p) = q_parent.get(current) {
                current = p.0;
            } else {
                break;
            }
        }

        let target_color = if button.mode == active_mode {
            Theme::ACCENT_PRIMARY
        } else {
            Theme::OLED_SURFACE
        };
        if bg.0 != target_color {
            bg.0 = target_color;
        }
    }
}

/// Updates pattern selector (`A..D`) button backgrounds when `TonaRackState` changes.
pub fn update_pattern_button_visuals(
    mut query: Query<(Entity, &SequencerPatternButton, &mut BackgroundColor)>,
    q_added: Query<(), Added<SequencerPatternButton>>,
    state: Res<crate::core::state::TonaRackState>,
    q_parent: Query<&ChildOf>,
    q_node_id: Query<&NodeId>,
) {
    if !state.is_changed() && q_added.is_empty() {
        return;
    }
    for (entity, button, mut bg) in &mut query {
        let Some(node_id) = find_sequencer_node_id(entity, &q_parent, &q_node_id) else {
            continue;
        };
        let Some(node_data) = state.nodes.get(&node_id.0) else {
            continue;
        };
        let Some(sequencer_state) = node_data.state.as_any().downcast_ref::<SequencerState>()
        else {
            continue;
        };
        let target_color = if sequencer_state.current_pattern_index == button.index {
            Theme::ACCENT_PRIMARY
        } else {
            Theme::OLED_SURFACE
        };
        if bg.0 != target_color {
            bg.0 = target_color;
        }
    }
}

/// Updates active track badge backgrounds when `TonaRackState` changes or rows spawn.
pub fn update_track_button_visuals(
    mut query: Query<(Entity, &SequencerTrackButton, &mut BackgroundColor)>,
    q_added: Query<(), Added<SequencerTrackButton>>,
    state: Res<crate::core::state::TonaRackState>,
    q_parent: Query<&ChildOf>,
    q_node_id: Query<&NodeId>,
) {
    if !state.is_changed() && q_added.is_empty() {
        return;
    }
    for (entity, button, mut bg) in &mut query {
        let Some(node_id) = find_sequencer_node_id(entity, &q_parent, &q_node_id) else {
            continue;
        };
        let Some(node_data) = state.nodes.get(&node_id.0) else {
            continue;
        };
        let Some(sequencer_state) = node_data.state.as_any().downcast_ref::<SequencerState>()
        else {
            continue;
        };
        let resolved_idx = resolve_sequencer_track_index(sequencer_state, button.index);
        let is_selected = sequencer_state.active_track_index == resolved_idx
            || sequencer_state.active_track_index == button.index;
        let target_color = if is_selected {
            Theme::ACCENT_PRIMARY
        } else {
            Theme::OLED_SURFACE
        };
        if bg.0 != target_color {
            bg.0 = target_color;
        }
    }
}

/// Updates the sequencer BPM numeric text readout only when BPM or edit buffer changes.
pub fn update_bpm_display(
    (mut query, mut scratch): (Query<&mut Text, With<BpmValueLabel>>, Local<String>),
    parent_query: Query<(Entity, Option<&BpmInputBuffer>), With<SequencerBpmDisplay>>,
    q_buffer_changed: Query<(), Changed<BpmInputBuffer>>,
    mut removed_buffers: RemovedComponents<BpmInputBuffer>,
    q_added_labels: Query<(), Added<BpmValueLabel>>,
    children_query: Query<&Children>,
    state: Res<crate::core::state::TonaRackState>,
) {
    let buf_removed = !removed_buffers.is_empty();
    for _ in removed_buffers.read() {}
    if !state.is_changed()
        && q_buffer_changed.is_empty()
        && !buf_removed
        && q_added_labels.is_empty()
    {
        return;
    }
    let Some(global_settings) = state.get_global::<crate::core::data_model::GlobalSettings>()
    else {
        return;
    };

    for (display_entity, buffer_opt) in &parent_query {
        if let Ok(children) = children_query.get(display_entity) {
            scratch.clear();
            let write_res = if let Some(buffer) = buffer_opt {
                write!(&mut *scratch, "{}|", buffer.0)
            } else {
                write!(&mut *scratch, "{:.1}", global_settings.bpm)
            };
            if let Err(err) = write_res {
                debug!("Failed to format sequencer BPM display: {err}");
                continue;
            }
            for child in children {
                if let Ok(mut text) = query.get_mut(*child)
                    && text.0 != *scratch
                {
                    text.0.clone_from(&scratch);
                }
            }
        }
    }
}

/// Updates length selector buttons (`16`, `32`, `64`) and their child `Text`'s `TextColor`.
pub fn update_length_button_visuals(
    mut q_buttons: Query<(
        &SequencerLengthButton,
        &mut BackgroundColor,
        &ChildOf,
        &Children,
    )>,
    mut q_child_text_color: Query<&mut TextColor, Without<SequencerLengthButton>>,
    q_settings: Query<&SequencerGridSettings>,
    q_settings_changed: Query<(), Changed<SequencerGridSettings>>,
    q_added_buttons: Query<(), Added<SequencerLengthButton>>,
    q_parent: Query<&ChildOf>,
) {
    if q_settings_changed.is_empty() && q_added_buttons.is_empty() {
        return;
    }
    for (btn, mut bg, child_of, children) in &mut q_buttons {
        let mut current = child_of.0;
        let mut active_steps = DEFAULT_GRID_STEP_COUNT;

        for _ in 0..MAX_ANCESTOR_DEPTH {
            if let Ok(settings) = q_settings.get(current) {
                active_steps = settings.step_count;
                break;
            }
            if let Ok(parent) = q_parent.get(current) {
                current = parent.0;
            } else {
                break;
            }
        }

        let (target_bg, target_text) = if btn.length == active_steps {
            (Theme::ACCENT_PRIMARY, Theme::TEXT_DARK)
        } else {
            (Theme::OLED_SURFACE, Theme::TEXT_PRIMARY)
        };
        if bg.0 != target_bg {
            bg.0 = target_bg;
        }
        for child in children {
            if let Ok(mut text_color) = q_child_text_color.get_mut(*child)
                && text_color.0 != target_text
            {
                text_color.0 = target_text;
            }
        }
    }
}

/// Shared hierarchy and audio-backend handles for interactive groove knob systems.
#[derive(bevy::ecs::system::SystemParam)]
pub struct GrooveCommitParams<'w, 's> {
    state: ResMut<'w, crate::core::state::TonaRackState>,
    q_knob: Query<'w, 's, &'static mut Knob, With<SequencerGrooveKnob>>,
    q_parent: Query<'w, 's, &'static ChildOf>,
    q_node_id: Query<'w, 's, &'static NodeId>,
    backend: Res<'w, AudioBackend>,
}

impl std::fmt::Debug for GrooveCommitParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrooveCommitParams").finish_non_exhaustive()
    }
}

fn commit_sequencer_groove(entity: Entity, new_amount: f32, params: &mut GrooveCommitParams) {
    let clamped = if new_amount.is_finite() {
        new_amount.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if let Ok(mut knob) = params.q_knob.get_mut(entity)
        && (knob.value - clamped).abs() > f32::EPSILON
    {
        knob.value = clamped;
        knob.effective_value = clamped;
    }

    let Some(node_id) = find_sequencer_node_id(entity, &params.q_parent, &params.q_node_id) else {
        return;
    };
    if let Some(node_data) = params.state.nodes.get_mut(&node_id.0)
        && let Some(seq_state) = node_data
            .state
            .as_any_mut()
            .downcast_mut::<SequencerState>()
    {
        seq_state.sequencer_data.groove_amount = clamped;
        seq_state.swing = clamped;
    }

    let msg = GraphMessage::Custom(std::sync::Arc::new(SequencerCommand::SetGrooveAmount(
        clamped,
    )));
    if let Err(err) = params
        .backend
        .command_sender
        .try_send(AudioCommand::SendNodeMessage(node_id.into(), msg))
    {
        error!("Failed to send sequencer groove update: {err:?}");
    }
}

type ChangedGrooveKnobQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction),
    (With<SequencerGrooveKnob>, Changed<Interaction>),
>;

/// Starts a drag or handles a quick click step on [`SequencerGrooveKnob`].
pub fn handle_groove_drag(
    q_pressed: ChangedGrooveKnobQuery,
    mut groove_drag: ResMut<GrooveInteractionState>,
    input: Res<ButtonInput<MouseButton>>,
    mut params: GrooveCommitParams,
) {
    for (entity, interaction) in &q_pressed {
        if *interaction == Interaction::Pressed {
            let current = find_sequencer_node_id(entity, &params.q_parent, &params.q_node_id)
                .and_then(|id| params.state.nodes.get(&id.0))
                .and_then(|nd| nd.state.as_any().downcast_ref::<SequencerState>())
                .map_or(0.0, |s| {
                    s.sequencer_data.groove_amount.max(s.swing).clamp(0.0, 1.0)
                });
            groove_drag.dragging = Some(entity);
            groove_drag.start_val = current;
            groove_drag.accumulated_drag = 0.0;
        }
    }

    if input.just_released(MouseButton::Left)
        && let Some(entity) = groove_drag.dragging.take()
        && groove_drag.accumulated_drag.abs() < GROOVE_CLICK_THRESHOLD_PX
    {
        let stepped =
            ((groove_drag.start_val / GROOVE_CLICK_STEP).round() + 1.0) * GROOVE_CLICK_STEP;
        let next_val = if groove_drag.start_val >= GROOVE_CLICK_WRAP_LIMIT || stepped > 1.0 {
            0.0
        } else {
            stepped.clamp(0.0, 1.0)
        };
        commit_sequencer_groove(entity, next_val, &mut params);
    }
}

/// Applies continuous vertical mouse drag motion to the active [`SequencerGrooveKnob`].
pub fn handle_groove_motion(
    mut groove_drag: ResMut<GrooveInteractionState>,
    mut motion_events: MessageReader<bevy::input::mouse::MouseMotion>,
    mut params: GrooveCommitParams,
) {
    let Some(entity) = groove_drag.dragging else {
        return;
    };
    let mut delta = 0.0f32;
    for ev in motion_events.read() {
        if ev.delta.y.is_finite() {
            delta -= ev.delta.y;
        }
    }
    if delta.abs() < MIN_GROOVE_MOTION_PX {
        return;
    }
    groove_drag.accumulated_drag += delta;
    let next_val = (groove_drag.start_val + groove_drag.accumulated_drag * GROOVE_DRAG_SENSITIVITY)
        .clamp(0.0, 1.0);
    commit_sequencer_groove(entity, next_val, &mut params);
}

type GrooveLabelQuery<'w, 's> =
    Query<'w, 's, (&'static mut Text, &'static mut TextColor), With<SequencerGrooveValueLabel>>;

/// Synchronizes the groove knob ring highlight and percentage readout when state changes.
pub fn update_groove_knob_visuals(
    state: Res<crate::core::state::TonaRackState>,
    mut q_knobs: Query<(Entity, &mut Knob, &mut BorderColor, &ChildOf), With<SequencerGrooveKnob>>,
    q_added: Query<(), Added<SequencerGrooveKnob>>,
    q_children: Query<&Children>,
    (mut q_labels, mut scratch): (GrooveLabelQuery, Local<String>),
    q_parent: Query<&ChildOf>,
    q_node_id: Query<&NodeId>,
) {
    if !state.is_changed() && q_added.is_empty() {
        return;
    }
    for (entity, mut knob, mut border, child_of) in &mut q_knobs {
        let Some(node_id) = find_sequencer_node_id(entity, &q_parent, &q_node_id) else {
            continue;
        };
        let Some(seq_state) = state
            .nodes
            .get(&node_id.0)
            .and_then(|nd| nd.state.as_any().downcast_ref::<SequencerState>())
        else {
            continue;
        };
        let raw = seq_state.sequencer_data.groove_amount.max(seq_state.swing);
        let amount = if raw.is_finite() {
            raw.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if (knob.value - amount).abs() > f32::EPSILON {
            knob.value = amount;
            knob.effective_value = amount;
        }
        let is_active = amount > GROOVE_ACTIVE_EPSILON;
        let ring_color = if is_active {
            Theme::ACCENT_PRIMARY
        } else {
            Theme::BORDER_HIGHLIGHT
        };
        let want_border = BorderColor::from(ring_color);
        if *border != want_border {
            *border = want_border;
        }
        if let Ok(siblings) = q_children.get(child_of.0) {
            scratch.clear();
            if let Err(err) = write!(&mut *scratch, "{:.0}%", amount * PERCENT_MULTIPLIER) {
                debug!("Failed to format sequencer groove percentage: {err}");
                continue;
            }
            let want_text_color = if is_active {
                Theme::ACCENT_PRIMARY
            } else {
                Theme::TEXT_SECONDARY
            };
            for sibling in siblings {
                if let Ok((mut text, mut tc)) = q_labels.get_mut(*sibling) {
                    if text.0 != *scratch {
                        text.0.clone_from(&scratch);
                    }
                    if tc.0 != want_text_color {
                        tc.0 = want_text_color;
                    }
                }
            }
        }
    }
}
