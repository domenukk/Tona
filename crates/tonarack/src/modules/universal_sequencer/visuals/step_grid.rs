//! Expanded multi-track step-button fill, label, and transport-synced playhead updates.

use std::fmt::Write as _;

use audio_engine::data_model::SequencerState;
use bevy::prelude::*;

use super::{
    DEFAULT_GRID_STEP_COUNT, MAX_ANCESTOR_DEPTH, PLAYHEAD_EMPTY_STEP_BG, PLAYHEAD_HIGHLIGHT_COLOR,
    STEP_MATCH_EPSILON, STEPS_PER_BEAT, active_transport_base_step, compact_track_accent,
    find_sequencer_node_status, resolve_pattern_playhead, resolve_sequencer_track_index,
};
use crate::{
    audio::{graph::NodeId, music::Transport},
    modules::universal_sequencer::{
        SequencerAutomationBar, SequencerGridSettings, SequencerRoot, SequencerStepButton,
        SequencerStepFill, SequencerUIState, SequencerViewMode, utils::usize_to_f32,
    },
    ui::{
        theme::Theme,
        widgets::{blocks_lens::NodeBypassed, node::NodeCollapsed},
    },
};

pub(super) const STEP_BUTTON_WIDTH: f32 = 22.0;
pub(super) const LABEL_AREA_WIDTH: f32 = 148.0;
const MAX_RATCHET: f32 = 8.0;
pub(super) const PERCENT_SCALE: f32 = 100.0;

type SequencerFillQuery<'w, 's> =
    Query<'w, 's, (&'static mut Node, &'static mut BackgroundColor), With<SequencerStepFill>>;

type RootUiContextQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static SequencerUIState,
        Option<&'static SequencerGridSettings>,
        Option<&'static Node>,
    ),
    Without<SequencerStepFill>,
>;

type StepButtonQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static SequencerStepButton,
        &'static mut BackgroundColor,
        Option<&'static mut BorderColor>,
        &'static ChildOf,
        &'static Children,
    ),
    Without<SequencerStepFill>,
>;

/// Read-only hierarchy and transport context for expanded sequencer visual updates.
#[derive(bevy::ecs::system::SystemParam)]
pub struct StepVisualContext<'w, 's> {
    pub state: Res<'w, crate::core::state::TonaRackState>,
    pub transport: Option<Res<'w, Transport>>,
    pub q_parent: Query<'w, 's, &'static ChildOf>,
    pub q_node: Query<'w, 's, (&'static NodeId, Has<NodeBypassed>, Has<NodeCollapsed>)>,
}

impl std::fmt::Debug for StepVisualContext<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StepVisualContext").finish_non_exhaustive()
    }
}

type ChangedRootFilter = (
    With<SequencerRoot>,
    Changed<Node>,
    Without<SequencerStepFill>,
    Without<SequencerAutomationBar>,
    Without<SequencerStepButton>,
);

/// Change-gating queries for expanded step grid & automation visuals.
#[derive(bevy::ecs::system::SystemParam)]
pub struct StepGridDirtyParams<'w, 's> {
    ui_changed: Query<'w, 's, (), Changed<SequencerUIState>>,
    settings_changed: Query<'w, 's, (), Changed<SequencerGridSettings>>,
    root_changed: Query<'w, 's, (), ChangedRootFilter>,
    added_steps: Query<'w, 's, (), Added<SequencerStepButton>>,
    added_bars: Query<'w, 's, (), Added<SequencerAutomationBar>>,
    bypass_added: Query<'w, 's, (), Added<NodeBypassed>>,
    bypass_removed: RemovedComponents<'w, 's, NodeBypassed>,
}

impl std::fmt::Debug for StepGridDirtyParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StepGridDirtyParams")
            .finish_non_exhaustive()
    }
}

impl StepGridDirtyParams<'_, '_> {
    pub(super) fn consume_and_check(
        &mut self,
        state_changed: bool,
        playhead_changed: bool,
    ) -> bool {
        let bypass_rem = !self.bypass_removed.is_empty();
        for _ in self.bypass_removed.read() {}
        state_changed
            || playhead_changed
            || !self.ui_changed.is_empty()
            || !self.settings_changed.is_empty()
            || !self.root_changed.is_empty()
            || !self.added_steps.is_empty()
            || !self.added_bars.is_empty()
            || !self.bypass_added.is_empty()
            || bypass_rem
    }
}

pub(super) fn try_despawn_entity(commands: &mut Commands, target: Entity) {
    match commands.get_entity(target) {
        Ok(mut cmds) => cmds.try_despawn(),
        Err(err) => debug!("Skipping despawn for {target:?}: {err}"),
    }
}

const fn compute_step_fill(
    view_mode: SequencerViewMode,
    note: Option<&audio_engine::data_model::NoteEvent>,
) -> (f32, Color) {
    let Some(n) = note else {
        return (0.0, Theme::BACKGROUND_DARK);
    };
    match view_mode {
        SequencerViewMode::Gate => (
            PERCENT_SCALE,
            if n.trigger {
                Theme::ACCENT_PRIMARY
            } else {
                Theme::TEXT_SECONDARY
            },
        ),
        SequencerViewMode::Velocity => (
            n.velocity.clamp(0.0, 1.0) * PERCENT_SCALE,
            Theme::ACCENT_PRIMARY,
        ),
        SequencerViewMode::Pitch => (PERCENT_SCALE, Theme::TEXT_SECONDARY),
        SequencerViewMode::Duration => (
            n.duration.clamp(0.0, 1.0) * PERCENT_SCALE,
            Theme::ACCENT_PRIMARY,
        ),
        SequencerViewMode::Probability => (
            n.probability.clamp(0.0, 1.0) * PERCENT_SCALE,
            Theme::ACCENT_ERROR,
        ),
        SequencerViewMode::Ratchet => (
            ((n.ratchet as f32) / MAX_RATCHET).clamp(0.0, 1.0) * PERCENT_SCALE,
            Theme::TEXT_SECONDARY,
        ),
        SequencerViewMode::Nudge | SequencerViewMode::Jump => (PERCENT_SCALE, Theme::TEXT_PRIMARY),
        SequencerViewMode::CV1 => (n.cv1.clamp(0.0, 1.0) * PERCENT_SCALE, Theme::ACCENT_PRIMARY),
        SequencerViewMode::CV2 => (n.cv2.clamp(0.0, 1.0) * PERCENT_SCALE, Theme::ACCENT_PRIMARY),
        SequencerViewMode::Reverse => (
            PERCENT_SCALE,
            if n.reverse_playback {
                Theme::ACCENT_PRIMARY
            } else {
                Theme::TEXT_SECONDARY
            },
        ),
    }
}

fn format_step_text_into(
    buf: &mut String,
    view_mode: SequencerViewMode,
    note: Option<&audio_engine::data_model::NoteEvent>,
) -> bool {
    buf.clear();
    let Some(n) = note else {
        return matches!(
            view_mode,
            SequencerViewMode::Pitch
                | SequencerViewMode::Duration
                | SequencerViewMode::Probability
                | SequencerViewMode::Ratchet
                | SequencerViewMode::Nudge
                | SequencerViewMode::CV1
                | SequencerViewMode::CV2
        );
    };
    let write_res = match view_mode {
        SequencerViewMode::Pitch => write!(buf, "{}", n.note),
        SequencerViewMode::Duration => write!(buf, "{:.1}", n.duration),
        SequencerViewMode::Probability => write!(buf, "{:.0}%", n.probability * PERCENT_SCALE),
        SequencerViewMode::Ratchet => write!(buf, "x{}", n.ratchet),
        SequencerViewMode::Nudge => {
            let sign = if n.nudge > 0.0 { "+" } else { "" };
            write!(buf, "{sign}{:.2}", n.nudge)
        }
        SequencerViewMode::CV1 => write!(buf, "{:.2}", n.cv1),
        SequencerViewMode::CV2 => write!(buf, "{:.2}", n.cv2),
        _ => return false,
    };
    if let Err(err) = write_res {
        debug!("Failed to format sequencer step text: {err}");
    }
    true
}

fn resolve_root_ui_context(
    start: Entity,
    q_ui: &RootUiContextQuery,
    q_parent: &Query<&ChildOf>,
) -> (SequencerViewMode, usize, bool) {
    let mut current = start;
    for _ in 0..MAX_ANCESTOR_DEPTH {
        if let Ok((ui_state, settings_opt, node_opt)) = q_ui.get(current) {
            let hidden = node_opt.is_some_and(|n| n.display == Display::None);
            let steps = settings_opt.map_or(DEFAULT_GRID_STEP_COUNT, |s| s.step_count.max(1));
            return (ui_state.view_mode, steps, hidden);
        }
        if let Ok(p) = q_parent.get(current) {
            current = p.0;
        } else {
            break;
        }
    }
    (SequencerViewMode::Gate, DEFAULT_GRID_STEP_COUNT, false)
}

fn resolve_step_fill_style(
    view_mode: SequencerViewMode,
    track: usize,
    is_playhead: bool,
    note: Option<&audio_engine::data_model::NoteEvent>,
) -> (Val, Color) {
    let (fill_height, mut fill_color) = compute_step_fill(view_mode, note);
    if fill_height > 0.0 {
        if is_playhead {
            fill_color = PLAYHEAD_HIGHLIGHT_COLOR;
        } else if matches!(
            view_mode,
            SequencerViewMode::Gate
                | SequencerViewMode::Velocity
                | SequencerViewMode::Duration
                | SequencerViewMode::CV1
                | SequencerViewMode::CV2
        ) && fill_color == Theme::ACCENT_PRIMARY
        {
            fill_color = compact_track_accent(track);
        }
    }
    (Val::Percent(fill_height), fill_color)
}

fn apply_step_children_visuals(
    children: &Children,
    target_height: Val,
    fill_color: Color,
    text_update: Option<&str>,
    q_fill: &mut SequencerFillQuery,
    q_text: &mut Query<&mut Text>,
) {
    for &child in children {
        if let Ok((mut node, mut inner_bg)) = q_fill.get_mut(child) {
            if node.height != target_height {
                node.height = target_height;
            }
            if inner_bg.0 != fill_color {
                inner_bg.0 = fill_color;
            }
        }
        if let Ok(mut text) = q_text.get_mut(child) {
            match text_update {
                Some(new_text) if text.0 != new_text => new_text.clone_into(&mut text.0),
                None if !text.0.is_empty() => text.0.clear(),
                _ => {}
            }
        }
    }
}

/// Updates step button fills, labels, and transport-synced loop playhead highlights.
pub fn update_step_button_visuals(
    mut query: StepButtonQuery,
    mut q_text: Query<&mut Text>,
    mut q_fill: SequencerFillQuery,
    q_ui: RootUiContextQuery,
    ctx: StepVisualContext,
    mut dirty: StepGridDirtyParams,
    (mut last_playhead_tick, mut text_scratch): (Local<Option<Option<i64>>>, Local<String>),
) {
    if query.is_empty() {
        return;
    }
    let tick = active_transport_base_step(ctx.transport.as_deref());
    let playhead_changed = *last_playhead_tick != Some(tick);
    if !dirty.consume_and_check(ctx.state.is_changed(), playhead_changed) {
        return;
    }
    *last_playhead_tick = Some(tick);

    for (button, mut bg, border_opt, parent, children) in &mut query {
        let (view_mode, grid_steps, root_hidden) =
            resolve_root_ui_context(parent.0, &q_ui, &ctx.q_parent);
        if root_hidden {
            continue;
        }
        let Some((node_id, is_bypassed, false)) =
            find_sequencer_node_status(parent.0, &ctx.q_parent, &ctx.q_node)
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

        let resolved_track = resolve_sequencer_track_index(seq_state, button.track);
        let track_opt = seq_state.sequencer_data.tracks.get(resolved_track);
        let pattern_opt = track_opt.and_then(|tr| tr.patterns.get(seq_state.current_pattern_index));
        let note = pattern_opt.and_then(|pattern| {
            pattern
                .active_notes()
                .iter()
                .find(|n| (n.step - usize_to_f32(button.step)).abs() < STEP_MATCH_EPSILON)
        });

        let is_playhead = !track_opt.is_some_and(|tr| tr.muted)
            && resolve_pattern_playhead(
                ctx.transport.as_deref(),
                is_bypassed,
                pattern_opt,
                Some(grid_steps),
            ) == Some(button.step);

        let target_bg = if is_playhead {
            PLAYHEAD_EMPTY_STEP_BG
        } else {
            Theme::BACKGROUND_DARK
        };
        if bg.0 != target_bg {
            bg.0 = target_bg;
        }

        if let Some(mut border) = border_opt {
            let want = BorderColor::from(if is_playhead {
                PLAYHEAD_HIGHLIGHT_COLOR
            } else if button.step.is_multiple_of(STEPS_PER_BEAT) {
                Theme::BORDER_HIGHLIGHT
            } else {
                Theme::BORDER_NODE
            });
            if *border != want {
                *border = want;
            }
        }

        let (target_height, fill_color) =
            resolve_step_fill_style(view_mode, button.track, is_playhead, note);
        let has_text = format_step_text_into(&mut text_scratch, view_mode, note);
        apply_step_children_visuals(
            children,
            target_height,
            fill_color,
            has_text.then_some(text_scratch.as_str()),
            &mut q_fill,
            &mut q_text,
        );
    }
}
