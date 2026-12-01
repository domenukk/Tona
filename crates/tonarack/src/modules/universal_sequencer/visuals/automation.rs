//! Automation-lane bar spawning, value extraction, and transport-synced playhead highlight.

use audio_engine::data_model::SequencerState;
use bevy::prelude::*;
use vut::Button;

use super::{
    MAX_ANCESTOR_DEPTH, PLAYHEAD_HIGHLIGHT_COLOR, active_transport_base_step, beat_margin_for_step,
    compact_track_accent, find_sequencer_node_status, resolve_pattern_playhead,
    step_grid::{
        LABEL_AREA_WIDTH, PERCENT_SCALE, STEP_BUTTON_WIDTH, StepGridDirtyParams, StepVisualContext,
        try_despawn_entity,
    },
};
use crate::{
    modules::universal_sequencer::{
        SequencerAutomationBar, SequencerAutomationLane, SequencerGridSettings, SequencerRoot,
        SequencerUIState, SequencerViewMode, ports::DynamicPortQueries,
    },
    ui::theme::Theme,
};

const AUTOMATION_BAR_HEIGHT: f32 = 40.0;
const MAX_VISUAL_DURATION_STEPS: f32 = 4.0;
const MIDI_NOTE_MAX: f32 = 127.0;
const JUMP_TARGET_RANGE: f32 = 32.0;
const JUMP_TARGET_OFFSET: f32 = 16.0;
const MIN_PLAYHEAD_AUTO_BAR_PCT: f32 = 8.0;

type SequencerQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Node,
        &'static SequencerGridSettings,
        &'static SequencerUIState,
        &'static Children,
    ),
    With<SequencerRoot>,
>;

type LaneQuery<'w, 's> = Query<'w, 's, (Entity, &'static Children), With<SequencerAutomationLane>>;

type AutomationLaneDirtyQuery<'w, 's> = Query<
    'w,
    's,
    (),
    (
        With<SequencerRoot>,
        Or<(
            Changed<SequencerUIState>,
            Changed<SequencerGridSettings>,
            Changed<Node>,
            Added<SequencerRoot>,
        )>,
    ),
>;

/// Lane lookup queries bundled for [`update_automation_lane`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct AutomationLaneQueries<'w, 's> {
    q_lane: LaneQuery<'w, 's>,
    q_empty_lane: Query<'w, 's, Entity, (With<SequencerAutomationLane>, Without<Children>)>,
    q_lane_vis: Query<'w, 's, &'static Visibility, With<SequencerAutomationLane>>,
    q_dirty: AutomationLaneDirtyQuery<'w, 's>,
}

impl std::fmt::Debug for AutomationLaneQueries<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AutomationLaneQueries")
            .finish_non_exhaustive()
    }
}

/// Extracts normalized `[0.0, 1.0]` automation value for `note` in `view_mode`.
const fn note_value_for_view_mode(
    note: &audio_engine::data_model::NoteEvent,
    view_mode: SequencerViewMode,
) -> f32 {
    let raw = match view_mode {
        SequencerViewMode::Velocity => note.velocity,
        SequencerViewMode::CV1 => note.cv1,
        SequencerViewMode::CV2 => note.cv2,
        SequencerViewMode::Probability => note.probability,
        SequencerViewMode::Nudge => f32::midpoint(note.nudge, 1.0),
        SequencerViewMode::Duration => note.duration / MAX_VISUAL_DURATION_STEPS,
        SequencerViewMode::Pitch => (note.note as f32) / MIDI_NOTE_MAX,
        SequencerViewMode::Jump => {
            let offset = match note.jump_target {
                Some(j) => j as f32,
                None => 0.0,
            };
            (offset + JUMP_TARGET_OFFSET) / JUMP_TARGET_RANGE
        }
        SequencerViewMode::Reverse if note.reverse_playback => 1.0,
        _ => 0.0,
    };
    if raw.is_finite() {
        raw.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn read_track_values(
    lane: Entity,
    step_count: usize,
    view_mode: SequencerViewMode,
    state: &crate::core::state::TonaRackState,
    queries: &DynamicPortQueries,
) -> Vec<f32> {
    let mut track_values = vec![0.0; step_count];
    let mut current = lane;
    let mut found_node_id = None;
    for _ in 0..MAX_ANCESTOR_DEPTH {
        if let Ok(node_id) = queries.node_id.get(current) {
            found_node_id = Some(*node_id);
            break;
        }
        if let Ok(parent) = queries.parent.get(current) {
            current = parent.0;
        } else {
            break;
        }
    }

    if let Some(node_id) = found_node_id
        && let Some(node_state) = state.nodes.get(&node_id.0)
        && let Some(seq_state) = node_state.state.as_any().downcast_ref::<SequencerState>()
    {
        let active_track = seq_state
            .active_track_index
            .min(seq_state.sequencer_data.tracks.len().saturating_sub(1));
        if let Some(track) = seq_state.sequencer_data.tracks.get(active_track)
            && let Some(pattern) = track.patterns.get(seq_state.current_pattern_index)
        {
            for note in pattern.active_notes() {
                let step_idx = note.step.round() as usize;
                if step_idx < step_count {
                    track_values[step_idx] = note_value_for_view_mode(note, view_mode);
                }
            }
        }
    }
    track_values
}

fn spawn_automation_bar(p: &mut ChildSpawnerCommands, step: usize, step_count: usize, val: f32) {
    p.spawn((
        Node {
            width: Val::Px(STEP_BUTTON_WIDTH),
            height: Val::Px(AUTOMATION_BAR_HEIGHT),
            margin: UiRect::right(beat_margin_for_step(step, step_count)),
            align_items: AlignItems::FlexEnd,
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ))
    .with_children(|bar_container| {
        bar_container.spawn((
            Button,
            Node {
                width: Val::Percent(PERCENT_SCALE),
                height: Val::Percent(val * PERCENT_SCALE),
                ..default()
            },
            BackgroundColor(Theme::ACCENT_PRIMARY),
            SequencerAutomationBar { step },
        ));
    });
}

fn populate_missing_automation_bars(
    commands: &mut Commands,
    lane: Entity,
    current_bars: usize,
    step_count: usize,
    track_values: &[f32],
) {
    match commands.get_entity(lane) {
        Ok(mut lane_cmds) => {
            lane_cmds.with_children(|p| {
                if current_bars == 0 {
                    p.spawn(Node {
                        width: Val::Px(LABEL_AREA_WIDTH),
                        ..default()
                    });
                }
                let start_step = current_bars.saturating_sub(1);
                for (step, &val) in track_values
                    .iter()
                    .enumerate()
                    .take(step_count)
                    .skip(start_step)
                {
                    spawn_automation_bar(p, step, step_count, val);
                }
            });
        }
        Err(err) => debug!("Skipping automation bar spawn for lane {lane:?}: {err}"),
    }
}

/// Spawns or hides automation lane step bars when edit mode or step length changes.
pub fn update_automation_lane(
    mut commands: Commands,
    q_sequencer: SequencerQuery,
    lanes: AutomationLaneQueries,
    state: Res<crate::core::state::TonaRackState>,
    queries: DynamicPortQueries,
) {
    if lanes.q_dirty.is_empty() {
        return;
    }
    for (root_node, settings, ui_state, children) in &q_sequencer {
        if root_node.display == Display::None {
            continue;
        }
        let is_parameter_mode = !matches!(
            ui_state.view_mode,
            SequencerViewMode::Gate | SequencerViewMode::Ratchet
        );

        let lane_entity = children
            .iter()
            .find(|&c| lanes.q_lane.contains(c) || lanes.q_empty_lane.contains(c));
        let Some(lane) = lane_entity else { continue };

        if !is_parameter_mode {
            if let Ok((_, lane_children)) = lanes.q_lane.get(lane) {
                for &child in lane_children {
                    try_despawn_entity(&mut commands, child);
                }
            }
            if lanes
                .q_lane_vis
                .get(lane)
                .is_ok_and(|v| *v != Visibility::Hidden)
                && let Ok(mut lane_cmds) = commands.get_entity(lane)
            {
                lane_cmds.try_insert(Visibility::Hidden);
            }
            continue;
        }

        if lanes
            .q_lane_vis
            .get(lane)
            .is_ok_and(|v| *v != Visibility::Inherited)
            && let Ok(mut lane_cmds) = commands.get_entity(lane)
        {
            lane_cmds.try_insert(Visibility::Inherited);
        }

        let step_count = settings.step_count;
        let current_bars = lanes.q_lane.get(lane).map_or(0, |(_, c)| c.len());
        let expected_children = step_count + 1;

        if current_bars < expected_children {
            let track_values =
                read_track_values(lane, step_count, ui_state.view_mode, &state, &queries);
            populate_missing_automation_bars(
                &mut commands,
                lane,
                current_bars,
                step_count,
                &track_values,
            );
        } else if current_bars > expected_children
            && let Ok((_, lane_children)) = lanes.q_lane.get(lane)
        {
            for &child in &lane_children[expected_children..] {
                try_despawn_entity(&mut commands, child);
            }
        }
    }
}

/// Updates automation bar heights and transport-synced playhead highlight when visible.
pub fn update_automation_bar_visuals(
    mut q_bars: Query<(
        &mut Node,
        &mut BackgroundColor,
        &SequencerAutomationBar,
        &ChildOf,
    )>,
    q_lane: Query<&ChildOf, With<SequencerAutomationLane>>,
    q_sequencer: Query<
        (&Node, &SequencerGridSettings, &SequencerUIState),
        Without<SequencerAutomationBar>,
    >,
    ctx: StepVisualContext,
    mut dirty: StepGridDirtyParams,
    mut last_playhead_tick: Local<Option<Option<i64>>>,
) {
    if q_bars.is_empty() {
        return;
    }
    let tick = active_transport_base_step(ctx.transport.as_deref());
    let playhead_changed = *last_playhead_tick != Some(tick);
    if !dirty.consume_and_check(ctx.state.is_changed(), playhead_changed) {
        return;
    }
    *last_playhead_tick = Some(tick);

    for (mut style, mut bg, bar, parent_entity) in &mut q_bars {
        // Bar sits inside `bar_container`, whose parent is `SequencerAutomationLane` (2 hops).
        let lane_parent = match q_lane.get(parent_entity.0) {
            Ok(direct) => direct,
            Err(direct_err) => match ctx.q_parent.get(parent_entity.0) {
                Ok(container_parent) => match q_lane.get(container_parent.0) {
                    Ok(grandparent) => grandparent,
                    Err(gp_err) => {
                        trace!("Skipping automation bar without lane ancestor: {gp_err}");
                        continue;
                    }
                },
                Err(parent_err) => {
                    trace!(
                        "Skipping automation bar without container parent ({direct_err}; {parent_err})"
                    );
                    continue;
                }
            },
        };
        let Ok((root_node, settings, ui_state)) = q_sequencer.get(lane_parent.0) else {
            continue;
        };
        if root_node.display == Display::None {
            continue;
        }
        let Some((node_id, is_bypassed, false)) =
            find_sequencer_node_status(lane_parent.0, &ctx.q_parent, &ctx.q_node)
        else {
            continue;
        };
        let Some(seq_state) = ctx
            .state
            .nodes
            .get(&node_id.0)
            .and_then(|nd| nd.state.as_any().downcast_ref::<SequencerState>())
        else {
            continue;
        };

        let active_track = seq_state
            .active_track_index
            .min(seq_state.sequencer_data.tracks.len().saturating_sub(1));
        let track_opt = seq_state.sequencer_data.tracks.get(active_track);
        let pattern_opt = track_opt.and_then(|t| t.patterns.get(seq_state.current_pattern_index));
        let val = pattern_opt.map_or(0.0, |pattern| {
            pattern
                .active_notes()
                .iter()
                .find(|n| (n.step.round() as usize) == bar.step)
                .map_or(0.0, |n| note_value_for_view_mode(n, ui_state.view_mode))
        });
        let is_playhead = resolve_pattern_playhead(
            ctx.transport.as_deref(),
            is_bypassed,
            pattern_opt,
            Some(settings.step_count.max(1)),
        ) == Some(bar.step);

        let raw_pct = val * PERCENT_SCALE;
        let pct = if is_playhead {
            raw_pct.max(MIN_PLAYHEAD_AUTO_BAR_PCT)
        } else {
            raw_pct
        };
        let target_height = Val::Percent(pct);
        if style.height != target_height {
            style.height = target_height;
        }
        let target_color = if is_playhead {
            PLAYHEAD_HIGHLIGHT_COLOR
        } else {
            compact_track_accent(active_track)
        };
        if bg.0 != target_color {
            bg.0 = target_color;
        }
    }
}
