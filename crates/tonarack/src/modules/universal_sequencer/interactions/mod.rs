//! Step, track, pattern, view-mode, transport, and generator interactions for `Universal Sequencer`.

mod bpm;
mod undo_cmd;

use audio_engine::data_model::{NoteEvent, PlaybackDirection, SequencerState};
use bevy::prelude::{
    ButtonInput, Changed, ChildOf, Children, Commands, Entity, Local, MessageReader, MouseButton,
    Query, Res, ResMut, Text, ToString, With, debug, error, info, warn,
};
pub use bpm::{handle_bpm_arrows, handle_bpm_drag, handle_bpm_input, handle_bpm_motion};
pub use undo_cmd::SequencerSnapshotCommand;
use undo_cmd::record_sequencer_undo;
use vut::Interaction;

use super::{
    SequencerArpModeButton, SequencerAutomationBar, SequencerClearButton,
    SequencerEuclideanGenerateButton, SequencerGridSettings, SequencerLengthButton,
    SequencerMutateButton, SequencerPatternButton, SequencerPlayButton,
    SequencerPlaybackDirectionButton, SequencerStepButton, SequencerTrackButton, SequencerUIState,
    SequencerViewMode, SequencerViewModeButton, StepInteractionState,
    ports::DynamicPortQueries,
    utils::{f32_to_u8, find_sequencer_node_id, usize_to_f32},
    visuals::resolve_sequencer_track_index,
};
use crate::audio::{
    backend::{AudioBackend, AudioCommand},
    graph::NodeId,
};

type ClearButtonQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction),
    (With<SequencerClearButton>, Changed<Interaction>),
>;

type LengthButtonQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static SequencerLengthButton,
        &'static ChildOf,
    ),
    Changed<Interaction>,
>;

type PlayInteractionQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static Children),
    (With<SequencerPlayButton>, Changed<Interaction>),
>;

type MutateButtonQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction, &'static SequencerMutateButton),
    Changed<Interaction>,
>;

type PlaybackDirectionButtonQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static SequencerPlaybackDirectionButton,
        &'static Children,
    ),
    Changed<Interaction>,
>;

type EuclideanGenerateButtonQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static SequencerEuclideanGenerateButton,
        &'static ChildOf,
    ),
    Changed<Interaction>,
>;

type ArpModeButtonQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static SequencerArpModeButton,
        &'static Children,
    ),
    Changed<Interaction>,
>;

type ChangedStepButtonQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static SequencerStepButton,
        &'static ChildOf,
    ),
    Changed<Interaction>,
>;

type ChangedAutoBarQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static SequencerAutomationBar,
        &'static ChildOf,
    ),
    Changed<Interaction>,
>;

type ChangedPatternButtonQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static SequencerPatternButton,
    ),
    Changed<Interaction>,
>;

type ChangedTrackButtonQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction, &'static SequencerTrackButton),
    Changed<Interaction>,
>;

type ChangedViewModeButtonQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static SequencerViewModeButton,
        &'static ChildOf,
    ),
    Changed<Interaction>,
>;

/// Drag sensitivity for velocity, probability, CV parameters.
const DRAG_SENSITIVITY_FINE: f32 = 0.01;
/// Drag sensitivity for duration.
const DRAG_SENSITIVITY_DURATION: f32 = 0.05;
/// Drag sensitivity for pitch and ratchet (semitone-like steps).
const DRAG_SENSITIVITY_COARSE: f32 = 0.1;
/// Default velocity for new gate notes.
const DEFAULT_GATE_VELOCITY: f32 = 0.8;
/// Default MIDI note for new gate notes.
const DEFAULT_GATE_NOTE: u8 = 60;
/// Maximum depth for parent traversal when looking for UI state.
const MAX_PARENT_TRAVERSAL_DEPTH: usize = 15;
/// Default mutation amount sent on clicking `[MUT]`.
const DEFAULT_MUTATE_PROBABILITY: f32 = 0.25;

/// Traverses up the entity hierarchy to find the `SequencerViewMode` from `SequencerUIState`.
fn find_view_mode(
    start_entity: Entity,
    q_ui_state: &Query<&SequencerUIState>,
    q_parent: &Query<&ChildOf>,
) -> SequencerViewMode {
    let mut current = start_entity;
    for _ in 0..MAX_PARENT_TRAVERSAL_DEPTH {
        if let Ok(ui_state) = q_ui_state.get(current) {
            return ui_state.view_mode;
        }
        if let Ok(p) = q_parent.get(current) {
            current = p.0;
        } else {
            break;
        }
    }
    SequencerViewMode::Gate
}

/// Looks up the sequencer state from an entity's node ID.
fn get_sequencer_state_mut<'a>(
    state: &'a mut crate::core::state::TonaRackState,
    entity: Entity,
    q_parent: &Query<&ChildOf>,
    q_node_id: &Query<&NodeId>,
) -> Option<&'a mut SequencerState> {
    let node_id = find_sequencer_node_id(entity, q_parent, q_node_id)?;
    let node_data = state.nodes.get_mut(&node_id.0)?;
    node_data
        .state
        .as_any_mut()
        .downcast_mut::<SequencerState>()
}

/// Reads the current value of a note parameter for the given view mode.
fn note_value_for_view_mode(
    pattern: &audio_engine::data_model::Pattern,
    step_f32: f32,
    view_mode: SequencerViewMode,
) -> f32 {
    let Some(note) = pattern
        .active_notes()
        .iter()
        .find(|n| (n.step - step_f32).abs() < 0.01)
    else {
        return 0.0;
    };
    match view_mode {
        SequencerViewMode::Velocity => note.velocity,
        SequencerViewMode::Pitch => f32::from(note.note),
        SequencerViewMode::Duration => note.duration,
        SequencerViewMode::Probability => note.probability,
        SequencerViewMode::Ratchet => f32::from(note.ratchet),
        SequencerViewMode::Nudge => note.nudge,
        SequencerViewMode::CV1 => note.cv1,
        SequencerViewMode::CV2 => note.cv2,
        SequencerViewMode::Jump => note.jump_target.map_or(0.0, f32::from),
        SequencerViewMode::Reverse => {
            if note.reverse_playback {
                1.0
            } else {
                0.0
            }
        }
        SequencerViewMode::Gate => 0.0,
    }
}

/// Toggles a gate note at the given step: removes if triggered, enables if untriggered, adds if absent.
fn toggle_gate_note(pattern: &mut audio_engine::data_model::Pattern, step_f32: f32) {
    let existing_note_idx = pattern
        .active_notes()
        .iter()
        .position(|n| (n.step - step_f32).abs() < 0.01);

    if let Some(idx) = existing_note_idx {
        let notes = pattern.active_notes_mut();
        if notes[idx].trigger {
            notes.remove(idx);
        } else {
            notes[idx].trigger = true;
        }
    } else {
        pattern.add_note(NoteEvent {
            step: step_f32,
            trigger: true,
            note_index: 0,
            velocity: DEFAULT_GATE_VELOCITY,
            duration: 1.0,
            note: DEFAULT_GATE_NOTE,
            ..Default::default()
        });
    }
}

/// Applies drag motion to a note's parameter based on the current view mode.
fn apply_step_motion_to_note(
    note: &mut NoteEvent,
    view_mode: SequencerViewMode,
    delta: f32,
    start_val: f32,
    accumulated_drag: f32,
) {
    match view_mode {
        SequencerViewMode::Velocity => {
            note.velocity = (note.velocity + delta * DRAG_SENSITIVITY_FINE).clamp(0.0, 1.0);
        }
        SequencerViewMode::Pitch => {
            let semitones = (accumulated_drag * DRAG_SENSITIVITY_COARSE).round();
            note.note = (start_val + semitones).clamp(0.0, 127.0) as u8;
        }
        SequencerViewMode::Duration => {
            note.duration = (start_val + accumulated_drag * DRAG_SENSITIVITY_DURATION).max(0.1);
        }
        SequencerViewMode::Probability => {
            note.probability =
                (start_val + accumulated_drag * DRAG_SENSITIVITY_FINE).clamp(0.0, 1.0);
        }
        SequencerViewMode::Ratchet => {
            let ratchets = (accumulated_drag * DRAG_SENSITIVITY_COARSE).round();
            note.ratchet = f32_to_u8((start_val + ratchets).clamp(1.0, 16.0));
        }
        SequencerViewMode::Nudge => {
            note.nudge = (start_val + accumulated_drag * DRAG_SENSITIVITY_FINE).clamp(-1.0, 1.0);
        }
        SequencerViewMode::CV1 => {
            note.cv1 = (start_val + accumulated_drag * DRAG_SENSITIVITY_FINE).clamp(0.0, 1.0);
        }
        SequencerViewMode::CV2 => {
            note.cv2 = (start_val + accumulated_drag * DRAG_SENSITIVITY_FINE).clamp(0.0, 1.0);
        }
        SequencerViewMode::Jump => {
            let jump_val = (start_val + (accumulated_drag * DRAG_SENSITIVITY_COARSE).round())
                .clamp(-16.0, 16.0);
            note.jump_target = if jump_val.abs() < 0.5 {
                None
            } else {
                Some(jump_val as i8)
            };
        }
        SequencerViewMode::Reverse => {
            let rev_val =
                (start_val + accumulated_drag * DRAG_SENSITIVITY_DURATION).clamp(0.0, 1.0);
            note.reverse_playback = rev_val > 0.5;
        }
        SequencerViewMode::Gate => {}
    }
}

/// Read-only hierarchy queries needed to resolve a sequencer step button's view mode and node ID.
#[derive(bevy::ecs::system::SystemParam)]
pub struct StepLookupQueries<'w, 's> {
    ui_state: Query<'w, 's, &'static SequencerUIState>,
    parent: Query<'w, 's, &'static ChildOf>,
    node_id: Query<'w, 's, &'static NodeId>,
}

impl std::fmt::Debug for StepLookupQueries<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StepLookupQueries").finish_non_exhaustive()
    }
}

/// Handles clicks and drag starts on [`SequencerStepButton`] cells.
pub fn handle_sequencer_step_interactions(
    mut commands: Commands,
    mut query: ChangedStepButtonQuery,
    mut state: ResMut<crate::core::state::TonaRackState>,
    lookup: StepLookupQueries,
    mut step_interaction: ResMut<StepInteractionState>,
    input: Res<ButtonInput<MouseButton>>,
) {
    for (entity, interaction, button, parent) in &mut query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let Some(node_id) = find_sequencer_node_id(entity, &lookup.parent, &lookup.node_id) else {
            continue;
        };
        let Some(sequencer_state) = state
            .nodes
            .get_mut(&node_id.0)
            .and_then(|nd| nd.state.as_any_mut().downcast_mut::<SequencerState>())
        else {
            continue;
        };
        let view_mode = find_view_mode(parent.0, &lookup.ui_state, &lookup.parent);
        let resolved_track = resolve_sequencer_track_index(sequencer_state, button.track);
        let current_pattern_idx = sequencer_state.current_pattern_index;

        if view_mode == SequencerViewMode::Gate {
            let before = sequencer_state.clone();
            if let Some(track) = sequencer_state
                .sequencer_data
                .tracks
                .get_mut(resolved_track)
                && let Some(pattern) = track.patterns.get_mut(current_pattern_idx)
            {
                let step_f32 = usize_to_f32(button.step);
                toggle_gate_note(pattern, step_f32);
                let after = sequencer_state.clone();
                record_sequencer_undo(&mut commands, node_id, "Toggle Step", before, after);
            }
        } else if let Some(track) = sequencer_state
            .sequencer_data
            .tracks
            .get_mut(resolved_track)
            && let Some(pattern) = track.patterns.get_mut(current_pattern_idx)
        {
            let step_f32 = usize_to_f32(button.step);
            let initial_val = note_value_for_view_mode(pattern, step_f32, view_mode);
            step_interaction.dragging_step = Some((entity, resolved_track, button.step));
            step_interaction.start_val = initial_val;
            step_interaction.accumulated_drag = 0.0;
        }
    }

    if input.just_released(MouseButton::Left) {
        step_interaction.dragging_step = None;
    }
}

/// Starts vertical parameter drags on [`SequencerAutomationBar`] columns.
pub fn handle_automation_lane_drag(
    mut query: ChangedAutoBarQuery,
    mut state: ResMut<crate::core::state::TonaRackState>,
    q_ui_state: Query<&SequencerUIState>,
    q_parent: Query<&ChildOf>,
    q_node_id: Query<&NodeId>,
    mut step_interaction: ResMut<StepInteractionState>,
) {
    for (entity, interaction, bar, parent) in &mut query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let Some(sequencer_state) =
            get_sequencer_state_mut(&mut state, entity, &q_parent, &q_node_id)
        else {
            continue;
        };
        let view_mode = find_view_mode(parent.0, &q_ui_state, &q_parent);
        if matches!(
            view_mode,
            SequencerViewMode::Gate | SequencerViewMode::Ratchet
        ) {
            continue;
        }

        let current_pattern_idx = sequencer_state.current_pattern_index;
        let max_track = sequencer_state
            .sequencer_data
            .tracks
            .len()
            .saturating_sub(1);
        let target_track = sequencer_state.active_track_index.min(max_track);

        if let Some(track) = sequencer_state.sequencer_data.tracks.get_mut(target_track)
            && let Some(pattern) = track.patterns.get_mut(current_pattern_idx)
        {
            let step_f32 = usize_to_f32(bar.step);
            let initial_val = note_value_for_view_mode(pattern, step_f32, view_mode);
            step_interaction.dragging_step = Some((entity, target_track, bar.step));
            step_interaction.start_val = initial_val;
            step_interaction.accumulated_drag = 0.0;
        }
    }
}

/// Applies mouse drag deltas to the actively dragged step or automation bar.
pub fn handle_step_motion(
    mut motion_events: MessageReader<bevy::input::mouse::MouseMotion>,
    mut step_interaction: ResMut<StepInteractionState>,
    mut state: ResMut<crate::core::state::TonaRackState>,
    q_ui_state: Query<&SequencerUIState>,
    q_parent: Query<&ChildOf>,
    q_node_id: Query<&NodeId>,
) {
    let Some((entity, track_idx, step)) = step_interaction.dragging_step else {
        return;
    };

    let mut delta = 0.0;
    for ev in motion_events.read() {
        delta -= ev.delta.y;
    }
    if delta.abs() < 0.001 {
        return;
    }
    step_interaction.accumulated_drag += delta;

    let Some(sequencer_state) = get_sequencer_state_mut(&mut state, entity, &q_parent, &q_node_id)
    else {
        return;
    };

    let view_mode = if let Ok(parent) = q_parent.get(entity) {
        find_view_mode(parent.0, &q_ui_state, &q_parent)
    } else {
        SequencerViewMode::Gate
    };

    let current_pattern_idx = sequencer_state.current_pattern_index;
    if let Some(track) = sequencer_state.sequencer_data.tracks.get_mut(track_idx)
        && let Some(pattern) = track.patterns.get_mut(current_pattern_idx)
        && let Some(note) = pattern
            .active_notes_mut()
            .iter_mut()
            .find(|n| (n.step - usize_to_f32(step)).abs() < 0.01)
    {
        apply_step_motion_to_note(
            note,
            view_mode,
            delta,
            step_interaction.start_val,
            step_interaction.accumulated_drag,
        );
    }
}

/// Switches pattern slot (`A..D`) when a [`SequencerPatternButton`] is clicked.
pub fn handle_pattern_interactions(
    mut query: ChangedPatternButtonQuery,
    mut state: ResMut<crate::core::state::TonaRackState>,
    q_parent: Query<&ChildOf>,
    q_node_id: Query<&NodeId>,
) {
    for (entity, interaction, button) in &mut query {
        if *interaction == Interaction::Pressed
            && let Some(sequencer_state) =
                get_sequencer_state_mut(&mut state, entity, &q_parent, &q_node_id)
        {
            sequencer_state.switch_pattern(button.index);
        }
    }
}

/// Selects the active sequencer track on [`SequencerTrackButton`] clicks, resolving
/// `[SY1..SY3]` rows onto canonical synth tracks (`8..=10`) when populated.
pub fn handle_track_interactions(
    mut query: ChangedTrackButtonQuery,
    mut state: ResMut<crate::core::state::TonaRackState>,
    q_parent: Query<&ChildOf>,
    q_node_id: Query<&NodeId>,
) {
    for (entity, interaction, button) in &mut query {
        if *interaction == Interaction::Pressed
            && let Some(sequencer_state) =
                get_sequencer_state_mut(&mut state, entity, &q_parent, &q_node_id)
        {
            sequencer_state.active_track_index =
                resolve_sequencer_track_index(sequencer_state, button.index);
        }
    }
}

/// Switches the active step-grid parameter edit mode.
pub fn handle_view_mode_interactions(
    mut query: ChangedViewModeButtonQuery,
    mut q_ui_state: Query<&mut SequencerUIState>,
    q_parent: Query<&ChildOf>,
) {
    for (interaction, button, parent_entity) in &mut query {
        if *interaction == Interaction::Pressed {
            let mut current = parent_entity.0;
            for _ in 0..10 {
                if let Ok(mut ui_state) = q_ui_state.get_mut(current) {
                    ui_state.view_mode = button.mode;
                    break;
                }
                if let Ok(p) = q_parent.get(current) {
                    current = p.0;
                } else {
                    break;
                }
            }
        }
    }
}

/// Clears all notes in the current pattern when `CLEAR` is pressed.
pub fn handle_clear_interaction(
    mut commands: Commands,
    mut query: ClearButtonQuery,
    mut state: ResMut<crate::core::state::TonaRackState>,
    q_parent: Query<&ChildOf>,
    q_node_id: Query<&NodeId>,
) {
    if query.is_empty() {
        return;
    }

    for (entity, interaction) in &mut query {
        if *interaction == Interaction::Pressed
            && let Some(node_id) = find_sequencer_node_id(entity, &q_parent, &q_node_id)
            && let Some(sequencer_state) = state
                .nodes
                .get_mut(&node_id.0)
                .and_then(|nd| nd.state.as_any_mut().downcast_mut::<SequencerState>())
        {
            let before = sequencer_state.clone();
            info!(
                "Clear button pressed! Clearing pattern {}",
                sequencer_state.current_pattern_index
            );
            sequencer_state
                .sequencer_data
                .clear(sequencer_state.current_pattern_index);
            let after = sequencer_state.clone();
            record_sequencer_undo(&mut commands, node_id, "Clear Pattern", before, after);
        }
    }
}

/// Updates grid length (`16`, `32`, `64`), persists it into [`SequencerState`], and notifies DSP.
pub fn handle_sequencer_length_interactions(
    mut commands: Commands,
    interaction_query: LengthButtonQuery,
    mut q_settings: Query<&mut SequencerGridSettings>,
    q_node_id: Query<&NodeId>,
    q_parent: Query<&ChildOf>,
    mut state: ResMut<crate::core::state::TonaRackState>,
    backend: Res<AudioBackend>,
) {
    use audio_engine::modules::sequencer::SequencerCommand;

    use crate::audio::graph::GraphMessage;
    for (interaction, btn, child_of) in &interaction_query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let mut current = child_of.0;
        for _ in 0..10 {
            if let Ok(mut settings) = q_settings.get_mut(current) {
                if settings.step_count != btn.length {
                    settings.step_count = btn.length;
                    if let Some(node_id) = find_sequencer_node_id(current, &q_parent, &q_node_id) {
                        if let Some(seq_state) = state
                            .nodes
                            .get_mut(&node_id.0)
                            .and_then(|nd| nd.state.as_any_mut().downcast_mut::<SequencerState>())
                        {
                            let before = seq_state.clone();
                            let pat_idx = seq_state.current_pattern_index;
                            for tr in &mut seq_state.sequencer_data.tracks {
                                if let Some(pat) = tr.patterns.get_mut(pat_idx) {
                                    pat.length = btn.length;
                                }
                            }
                            let after = seq_state.clone();
                            record_sequencer_undo(
                                &mut commands,
                                node_id,
                                "Pattern Length",
                                before,
                                after,
                            );
                        }
                        let cmd = SequencerCommand::SetGlobalLength(btn.length);
                        let msg = GraphMessage::Custom(std::sync::Arc::new(cmd));
                        if let Err(e) = backend
                            .command_sender
                            .try_send(AudioCommand::SendNodeMessage(node_id.into(), msg))
                        {
                            error!("Failed to send length command: {:?}", e);
                        }
                    } else {
                        warn!("Could not find NodeId for Sequencer at {:?}", current);
                    }
                }
                break;
            }
            if let Ok(parent) = q_parent.get(current) {
                current = parent.0;
            } else {
                break;
            }
        }
    }
}

pub use self::handle_play_interaction as handle_play_button_interaction;

/// Toggles global playback from the sequencer's embedded play/stop button.
pub fn handle_play_interaction(
    mut q_interaction: PlayInteractionQuery,
    mut q_icon: Query<&mut crate::ui::widgets::svg_icons::SvgIcon>,
    backend: Res<AudioBackend>,
    mut transport: Option<ResMut<crate::audio::music::Transport>>,
    mut is_playing: Local<bool>,
) {
    for (interaction, children) in &mut q_interaction {
        if *interaction == Interaction::Pressed {
            let playing = transport.as_ref().map_or(!*is_playing, |t| !t.is_playing);
            *is_playing = playing;
            if let Some(ref mut t) = transport {
                t.is_playing = playing;
            }

            if let Err(e) = backend
                .command_sender
                .try_send(AudioCommand::SetTransportPlaying(playing))
            {
                error!("Failed to send play command: {:?}", e);
            }

            let want_icon = if playing {
                crate::ui::widgets::svg_icons::SvgIconKind::StopSquare
            } else {
                crate::ui::widgets::svg_icons::SvgIconKind::PlayTriangle
            };
            for &child in children {
                if let Ok(mut icon) = q_icon.get_mut(child)
                    && icon.kind != want_icon
                {
                    icon.kind = want_icon;
                }
            }
        }
    }
}

fn find_ancestor_node_id(start: Entity, queries: &DynamicPortQueries) -> Option<NodeId> {
    let mut current = start;
    for _ in 0..10 {
        if let Ok(node_id) = queries.node_id.get(current) {
            return Some(*node_id);
        }
        if let Ok(parent) = queries.parent.get(current) {
            current = parent.0;
        } else {
            break;
        }
    }
    None
}

/// Sends a pattern mutation command for the clicked track row on its owning sequencer.
pub fn handle_mutate_generator_interactions(
    interaction_query: MutateButtonQuery,
    queries: DynamicPortQueries,
    state: Res<crate::core::state::TonaRackState>,
    backend: Res<AudioBackend>,
) {
    for (btn_entity, interaction, btn) in &interaction_query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let Some(node_id) = find_ancestor_node_id(btn_entity, &queries) else {
            continue;
        };
        let target_track = state
            .nodes
            .get(&node_id.0)
            .and_then(|nd| nd.state.as_any().downcast_ref::<SequencerState>())
            .map_or(btn.track, |s| resolve_sequencer_track_index(s, btn.track));
        let cmd = audio_engine::modules::sequencer::SequencerCommand::MutatePattern(
            target_track,
            DEFAULT_MUTATE_PROBABILITY,
        );
        let msg = crate::audio::graph::GraphMessage::Custom(std::sync::Arc::new(cmd));
        if let Err(e) = backend
            .command_sender
            .try_send(AudioCommand::SendNodeMessage(node_id.into(), msg))
        {
            error!("Failed to mutate rhythm: {:?}", e);
        }
    }
}

/// Cycles per-track [`PlaybackDirection`] (`Forward -> Backward -> PingPong -> Random -> Drunk`).
pub fn handle_playback_direction_interactions(
    mut commands: Commands,
    interaction_query: PlaybackDirectionButtonQuery,
    mut q_text: Query<&mut Text>,
    queries: DynamicPortQueries,
    mut state: ResMut<crate::core::state::TonaRackState>,
    backend: Res<AudioBackend>,
) {
    for (btn_entity, interaction, btn, children) in &interaction_query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let Some(node_id) = find_ancestor_node_id(btn_entity, &queries) else {
            continue;
        };
        let Some(s) = state
            .nodes
            .get_mut(&node_id.0)
            .and_then(|nd| nd.state.as_any_mut().downcast_mut::<SequencerState>())
        else {
            continue;
        };
        let before = s.clone();
        let target_track = resolve_sequencer_track_index(s, btn.track);
        let curr_pat = s.current_pattern_index;
        let Some(pattern) = s
            .sequencer_data
            .tracks
            .get_mut(target_track)
            .and_then(|tr| tr.patterns.get_mut(curr_pat))
        else {
            continue;
        };

        let (next_dir, lbl) = match pattern.playback_direction {
            PlaybackDirection::Forward => (PlaybackDirection::Backward, "BCK"),
            PlaybackDirection::Backward => (PlaybackDirection::PingPong, "PNG"),
            PlaybackDirection::PingPong => (PlaybackDirection::Random, "RND"),
            PlaybackDirection::Random => (PlaybackDirection::Drunk, "DRK"),
            PlaybackDirection::Drunk => (PlaybackDirection::Forward, "FWD"),
        };
        pattern.playback_direction = next_dir;
        let after = s.clone();
        record_sequencer_undo(&mut commands, node_id, "Playback Direction", before, after);

        for &child in children {
            if let Ok(mut text) = q_text.get_mut(child) {
                text.0 = lbl.into();
            }
        }

        let cmd = audio_engine::modules::sequencer::SequencerCommand::SetPlaybackDirection(
            target_track,
            next_dir,
        );
        let msg = crate::audio::graph::GraphMessage::Custom(std::sync::Arc::new(cmd));
        if let Err(e) = backend
            .command_sender
            .try_send(AudioCommand::SendNodeMessage(node_id.into(), msg))
        {
            error!("Failed to change playback direction: {:?}", e);
        }
    }
}

/// Triggers Euclidean rhythm generation on the clicked track row of its owning sequencer.
pub fn handle_euclidean_generator_interactions(
    interaction_query: EuclideanGenerateButtonQuery,
    queries: DynamicPortQueries,
    state: Res<crate::core::state::TonaRackState>,
    backend: Res<AudioBackend>,
) {
    for (btn_entity, interaction, btn, _) in &interaction_query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let Some(node_id) = find_ancestor_node_id(btn_entity, &queries) else {
            continue;
        };
        let target_track = state
            .nodes
            .get(&node_id.0)
            .and_then(|nd| nd.state.as_any().downcast_ref::<SequencerState>())
            .map_or(btn.track, |s| resolve_sequencer_track_index(s, btn.track));
        let cmd =
            audio_engine::modules::sequencer::SequencerCommand::GenerateEuclidean(target_track);
        let msg = crate::audio::graph::GraphMessage::Custom(std::sync::Arc::new(cmd));
        if let Err(e) = backend
            .command_sender
            .try_send(AudioCommand::SendNodeMessage(node_id.into(), msg))
        {
            error!("Failed to generate euclidean rhythm: {:?}", e);
        }
    }
}

/// Cycles chord arpeggiator mode (`Off -> Up -> Down -> Random`) on the clicked track row.
pub fn handle_arpmode_interactions(
    mut commands: Commands,
    interaction_query: ArpModeButtonQuery,
    mut q_text: Query<&mut Text>,
    queries: DynamicPortQueries,
    mut state: ResMut<crate::core::state::TonaRackState>,
    backend: Res<AudioBackend>,
) {
    for (btn_entity, interaction, btn, children) in &interaction_query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let Some(node_id) = find_ancestor_node_id(btn_entity, &queries) else {
            continue;
        };
        let Some(seq_state) = state
            .nodes
            .get_mut(&node_id.0)
            .and_then(|nd| nd.state.as_any_mut().downcast_mut::<SequencerState>())
        else {
            continue;
        };
        let before = seq_state.clone();
        let target_track = resolve_sequencer_track_index(seq_state, btn.track);
        let Some(track) = seq_state.sequencer_data.tracks.get_mut(target_track) else {
            debug!("Skipping arp mode update for out-of-range track {target_track}");
            continue;
        };

        let (next_mode, mode_str) = match track.arp_mode {
            audio_engine::data_model::ArpMode::Off => {
                (audio_engine::data_model::ArpMode::Up, "A:UP")
            }
            audio_engine::data_model::ArpMode::Up => {
                (audio_engine::data_model::ArpMode::Down, "A:DN")
            }
            audio_engine::data_model::ArpMode::Down => {
                (audio_engine::data_model::ArpMode::Random, "A:RN")
            }
            audio_engine::data_model::ArpMode::Random => {
                (audio_engine::data_model::ArpMode::Off, "ARP")
            }
        };
        track.arp_mode = next_mode;
        let after = seq_state.clone();
        record_sequencer_undo(&mut commands, node_id, "Arp Mode", before, after);

        for &child in children {
            if let Ok(mut text) = q_text.get_mut(child) {
                text.0 = mode_str.to_string();
            }
        }

        let cmd =
            audio_engine::modules::sequencer::SequencerCommand::SetArpMode(target_track, next_mode);
        let msg = crate::audio::graph::GraphMessage::Custom(std::sync::Arc::new(cmd));
        if let Err(e) = backend
            .command_sender
            .try_send(AudioCommand::SendNodeMessage(node_id.into(), msg))
        {
            error!("Failed to update arp mode: {:?}", e);
        }
    }
}
