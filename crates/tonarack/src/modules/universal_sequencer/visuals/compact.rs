//! Collapsed compact LED matrix, touch step toggling, triplet/polymeter bar, and dynamic track-row synchronization for `Universal Sequencer`.

use std::sync::Arc;

use audio_engine::data_model::{NoteEvent, SequencerState};
use bevy::prelude::*;
use vut::Interaction;

use super::{
    COMPACT_STEP_COUNT, MAX_ANCESTOR_DEPTH, PLAYHEAD_HIGHLIGHT_COLOR, STEP_MATCH_EPSILON,
    active_transport_base_step, compact_track_accent, find_sequencer_node_status,
    resolve_pattern_playhead, resolve_sequencer_track_index, step_grid::StepVisualContext,
};
use crate::{
    audio::{
        backend::{AudioBackend, AudioCommand},
        graph::{AudioGraph, NodeId},
    },
    core::state::TonaRackState,
    modules::universal_sequencer::{
        SequencerCompactOverview, SequencerCompactStepCell, components::SequencerCompactTrackRow,
        ports::compute_compact_visible_track_rows, utils::usize_to_f32,
    },
    ui::widgets::{blocks_lens::NodeBypassed, node::NodeCollapsed},
};

/// Calm dark background for inactive steps in the compact LED overview.
const COMPACT_STEP_INACTIVE_BG: Color = Color::srgb(0.13, 0.15, 0.20);
/// Dimmed background for steps beyond `pattern.length` (e.g. steps `12..16` in `1/8T` triplet mode).
const COMPACT_STEP_BEYOND_LENGTH_BG: Color = Color::srgba(0.08, 0.09, 0.12, 0.45);
/// Subtle alpha applied to a track's accent color when the playhead crosses an empty step.
const COMPACT_PLAYHEAD_EMPTY_ALPHA: f32 = 0.34;
const DIVISION_PILL_IDLE_BG: Color = Color::srgb(0.14, 0.16, 0.21);
const DIVISION_PILL_ACTIVE_BG: Color = Color::srgb(0.76, 0.48, 0.14);
const DIVISION_PILL_IDLE_TEXT: Color = Color::srgb(0.76, 0.81, 0.89);

/// Musical time-division, tuplet, polymeter, and Euclidean rhythm presets on `Universal Sequencer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SequencerDivisionPreset {
    /// Standard 4/4 16th notes (`time_division = 1.0`, `length = 16`).
    Sixteenth,
    /// True 8th-note triplets: 3 steps per beat, 12 steps per 4/4 bar (`time_division = 0.75`, `length = 12`).
    EighthTriplet,
    /// True 16th-note sextuplet/triplets: 6 steps per beat, 24 steps per bar (`time_division = 1.5`, `length = 24`).
    SixteenthTriplet,
    /// Odd 7/8 polymeter (`time_division = 1.0`, `length = 14`).
    SevenEight,
    /// One-tap Euclidean polyrhythm generator (`5/16`, `7/16`, `5/12`) on track 0 / active track.
    Euclidean,
}

impl SequencerDivisionPreset {
    pub const ALL: [Self; 5] = [
        Self::Sixteenth,
        Self::EighthTriplet,
        Self::SixteenthTriplet,
        Self::SevenEight,
        Self::Euclidean,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sixteenth => "1/16",
            Self::EighthTriplet => "1/8T",
            Self::SixteenthTriplet => "1/16T",
            Self::SevenEight => "7/8",
            Self::Euclidean => "Euclid",
        }
    }

    #[must_use]
    pub const fn division_and_length(self) -> Option<(f32, usize)> {
        match self {
            Self::Sixteenth => Some((1.0, 16)),
            Self::EighthTriplet => Some((0.75, 12)),
            Self::SixteenthTriplet => Some((1.5, 24)),
            Self::SevenEight => Some((1.0, 14)),
            Self::Euclidean => None,
        }
    }
}

/// Button on the `Universal Sequencer` rhythm footer applying a [`SequencerDivisionPreset`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SequencerRhythmPresetButton {
    pub preset: SequencerDivisionPreset,
}

fn default_note_for_compact_row(
    seq_state: &SequencerState,
    track_idx: usize,
    row_idx: usize,
) -> u8 {
    if let Some(note) = seq_state
        .sequencer_data
        .tracks
        .get(track_idx)
        .and_then(|tr| tr.patterns.get(seq_state.current_pattern_index))
        .and_then(|p| p.notes.iter().find(|n| n.trigger).map(|n| n.note))
    {
        return note;
    }
    match row_idx {
        0 => 36,
        1 => 48,
        2 => 60,
        _ => 67,
    }
}

fn push_sequencer_state_to_audio(
    backend: Option<&AudioBackend>,
    node_id: NodeId,
    state: &SequencerState,
) {
    if let Some(be) = backend
        && let Err(err) = be.command_sender.send(AudioCommand::SendNodeMessage(
            node_id.into(),
            audio_engine::graph::GraphMessage::Custom(Arc::new(state.clone())),
        ))
    {
        warn!("Failed syncing UniversalSequencer state to audio {node_id:?}: {err:?}");
    }
}

type CompactStepPressQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static SequencerCompactStepCell,
    ),
    Changed<Interaction>,
>;

type RhythmPresetPressQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static SequencerRhythmPresetButton,
    ),
    Changed<Interaction>,
>;

type RhythmPresetVisualQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static SequencerRhythmPresetButton,
        &'static mut BackgroundColor,
        &'static Children,
    ),
>;

type CompactHierarchyQueries<'w, 's> = (
    Query<'w, 's, &'static ChildOf>,
    Query<'w, 's, (&'static NodeId, Has<NodeBypassed>, Has<NodeCollapsed>)>,
);

type CompactEngineRefs<'w> = (
    Option<ResMut<'w, TonaRackState>>,
    Option<Res<'w, AudioBackend>>,
    Option<ResMut<'w, crate::audio::music::Transport>>,
);

fn rescale_pattern_notes_for_division(
    pat: &mut audio_engine::data_model::Pattern,
    old_div: f32,
    new_div: f32,
    new_len: usize,
) {
    if old_div <= 0.0 || new_div <= 0.0 || (new_div - old_div).abs() <= 1e-4 {
        return;
    }
    let ratio = new_div / old_div;
    let max_step = new_len.saturating_sub(1);
    let mut rescaled: Vec<NoteEvent> = Vec::with_capacity(pat.notes.len());
    for mut note in pat.notes.drain(..) {
        let mapped_step = ((note.step * ratio).round().max(0.0) as usize).min(max_step);
        note.step = usize_to_f32(mapped_step);
        note.duration = (note.duration * ratio).clamp(0.15, 16.0);
        if !rescaled
            .iter()
            .any(|n| n.note == note.note && (n.step - note.step).abs() < STEP_MATCH_EPSILON)
        {
            rescaled.push(note);
        }
    }
    pat.notes = rescaled;
}

fn sync_transport_meter_for_preset(
    transport_opt: Option<&mut crate::audio::music::Transport>,
    preset: SequencerDivisionPreset,
) {
    const FOUR_FOUR_SIG: (f64, u16, u16) = (0.0, 4, 4);
    const SEVEN_EIGHT_SIG: (f64, u16, u16) = (0.0, 7, 8);
    const FOUR_BARS_4_4_BEATS: f64 = 16.0;
    const FOUR_BARS_7_8_BEATS: f64 = 14.0;
    let Some(transport) = transport_opt else {
        return;
    };
    let (target_sig, target_loop_end, prev_default_loop) = match preset {
        SequencerDivisionPreset::SevenEight => {
            (SEVEN_EIGHT_SIG, FOUR_BARS_7_8_BEATS, FOUR_BARS_4_4_BEATS)
        }
        SequencerDivisionPreset::Sixteenth
        | SequencerDivisionPreset::EighthTriplet
        | SequencerDivisionPreset::SixteenthTriplet
        | SequencerDivisionPreset::Euclidean => {
            (FOUR_FOUR_SIG, FOUR_BARS_4_4_BEATS, FOUR_BARS_7_8_BEATS)
        }
    };
    if transport.time_sig_map.as_slice() != [target_sig] {
        transport.time_sig_map = vec![target_sig];
    }
    if (transport.loop_end - prev_default_loop).abs() < 1e-4 {
        transport.loop_end = target_loop_end;
    }
}

/// Handles direct finger/mouse step toggling and 1-tap triplet/polymeter/Euclidean presets on
/// `Universal Sequencer` cards.
pub fn handle_compact_sequencer_interactions(
    step_press_q: CompactStepPressQuery,
    rhythm_press_q: RhythmPresetPressQuery,
    mut rhythm_btns: RhythmPresetVisualQuery,
    mut text_q: Query<&mut TextColor>,
    (q_parent, q_node): CompactHierarchyQueries,
    (mut tonarack_state, backend, mut transport): CompactEngineRefs,
    mut euclid_cycle: Local<u8>,
) {
    let mut mutated_nodes: Vec<NodeId> = Vec::new();

    if let Some(ref mut state) = tonarack_state {
        for (ent, inter, cell) in &step_press_q {
            if *inter != Interaction::Pressed {
                continue;
            }
            let Some((node_id, _, _)) = find_sequencer_node_status(ent, &q_parent, &q_node) else {
                continue;
            };
            let Some(nd) = state.nodes.get_mut(&node_id.0) else {
                continue;
            };
            let Some(seq_state) = nd.state.as_any_mut().downcast_mut::<SequencerState>() else {
                continue;
            };
            let track_idx = resolve_sequencer_track_index(seq_state, cell.track);
            let default_note = default_note_for_compact_row(seq_state, track_idx, cell.track);
            let pat_idx = seq_state.current_pattern_index;
            if let Some(pattern) = seq_state
                .sequencer_data
                .tracks
                .get_mut(track_idx)
                .and_then(|tr| tr.patterns.get_mut(pat_idx))
            {
                let step_f = usize_to_f32(cell.step);
                if cell.step >= pattern.length {
                    pattern.length = (cell.step + 1).max(pattern.length);
                }
                if let Some(pos) = pattern
                    .notes
                    .iter()
                    .position(|n| n.trigger && (n.step - step_f).abs() < STEP_MATCH_EPSILON)
                {
                    pattern.notes.remove(pos);
                } else {
                    pattern.add_note(NoteEvent {
                        step: step_f,
                        note: default_note,
                        velocity: 0.86,
                        duration: 0.85,
                        trigger: true,
                        ..Default::default()
                    });
                }
                push_sequencer_state_to_audio(backend.as_deref(), node_id, seq_state);
                mutated_nodes.push(node_id);
            }
        }

        for (ent, inter, btn) in &rhythm_press_q {
            if *inter != Interaction::Pressed {
                continue;
            }
            let Some((node_id, _, _)) = find_sequencer_node_status(ent, &q_parent, &q_node) else {
                continue;
            };
            let Some(nd) = state.nodes.get_mut(&node_id.0) else {
                continue;
            };
            let Some(seq_state) = nd.state.as_any_mut().downcast_mut::<SequencerState>() else {
                continue;
            };
            let pat_idx = seq_state.current_pattern_index;
            if let Some((div, len)) = btn.preset.division_and_length() {
                for tr in &mut seq_state.sequencer_data.tracks {
                    if let Some(pat) = tr.patterns.get_mut(pat_idx) {
                        let old_div = pat.time_division;
                        rescale_pattern_notes_for_division(pat, old_div, div, len);
                        pat.time_division = div;
                        pat.length = len;
                    }
                }
            } else {
                // Bar-locked Euclidean groove generator (`5/16`, `7/16`, `5/12` triplet)
                const EUCLID_PATTERNS: [(usize, usize, f32); 3] =
                    [(5, 16, 1.0), (7, 16, 1.0), (5, 12, 0.75)];
                const DRUM_SNARE_MIDI: u8 = 38;
                const DRUM_CHH_MIDI: u8 = 42;
                let (hits, steps, div) =
                    EUCLID_PATTERNS[usize::from(*euclid_cycle) % EUCLID_PATTERNS.len()];
                *euclid_cycle = euclid_cycle.wrapping_add(1);
                // Keep all tracks aligned to the same bar grid when cycling Euclidean subdivisions.
                for tr in &mut seq_state.sequencer_data.tracks {
                    if let Some(pat) = tr.patterns.get_mut(pat_idx) {
                        let old_div = pat.time_division;
                        rescale_pattern_notes_for_division(pat, old_div, div, steps);
                        pat.time_division = div;
                        pat.length = steps;
                    }
                }
                let target_row = 0usize;
                let track_idx = resolve_sequencer_track_index(seq_state, target_row);
                let root_note = default_note_for_compact_row(seq_state, track_idx, target_row);
                let is_drum_lane = root_note == 36;
                if let Some(pat) = seq_state
                    .sequencer_data
                    .tracks
                    .get_mut(track_idx)
                    .and_then(|tr| tr.patterns.get_mut(pat_idx))
                {
                    pat.notes.clear();
                    let backbeat_a = steps / 4;
                    let backbeat_b = (steps * 3) / 4;
                    for s in 0..steps {
                        let kick_hit = (s * hits) % steps < hits;
                        if kick_hit {
                            pat.add_note(NoteEvent {
                                step: usize_to_f32(s),
                                note: root_note,
                                velocity: if s == 0 { 0.96 } else { 0.82 },
                                duration: 0.75,
                                trigger: true,
                                ..Default::default()
                            });
                        }
                        if is_drum_lane && (s == backbeat_a || s == backbeat_b) {
                            pat.add_note(NoteEvent {
                                step: usize_to_f32(s),
                                note: DRUM_SNARE_MIDI,
                                velocity: 0.88,
                                duration: 0.5,
                                trigger: true,
                                ..Default::default()
                            });
                        }
                        if is_drum_lane && !kick_hit && s % 2 == 1 {
                            pat.add_note(NoteEvent {
                                step: usize_to_f32(s),
                                note: DRUM_CHH_MIDI,
                                velocity: 0.64,
                                duration: 0.35,
                                trigger: true,
                                ..Default::default()
                            });
                        }
                    }
                }
            }
            sync_transport_meter_for_preset(transport.as_deref_mut(), btn.preset);
            push_sequencer_state_to_audio(backend.as_deref(), node_id, seq_state);
            mutated_nodes.push(node_id);
        }
    }

    let state_changed = tonarack_state
        .as_ref()
        .is_some_and(DetectChanges::is_changed);
    if mutated_nodes.is_empty() && !state_changed {
        return;
    }

    let Some(ref state) = tonarack_state else {
        return;
    };
    for (ent, btn, mut bg, children) in &mut rhythm_btns {
        let Some((node_id, _, _)) = find_sequencer_node_status(ent, &q_parent, &q_node) else {
            continue;
        };
        let active_div_len = state
            .nodes
            .get(&node_id.0)
            .and_then(|nd| nd.state.as_any().downcast_ref::<SequencerState>())
            .and_then(|ss| {
                let pat = ss
                    .sequencer_data
                    .tracks
                    .first()?
                    .patterns
                    .get(ss.current_pattern_index)?;
                Some((pat.time_division, pat.length))
            });
        let is_active = btn
            .preset
            .division_and_length()
            .zip(active_div_len)
            .is_some_and(|((want_div, want_len), (cur_div, cur_len))| {
                (want_div - cur_div).abs() < 0.02 && want_len == cur_len
            });
        let want_bg = if is_active {
            DIVISION_PILL_ACTIVE_BG
        } else {
            DIVISION_PILL_IDLE_BG
        };
        if bg.0 != want_bg {
            bg.0 = want_bg;
        }
        let want_fg = if is_active {
            Color::WHITE
        } else {
            DIVISION_PILL_IDLE_TEXT
        };
        for &ch in children {
            if let Ok(mut tc) = text_q.get_mut(ch)
                && tc.0 != want_fg
            {
                tc.0 = want_fg;
            }
        }
    }
}

/// Synchronizes `Display::Flex` / `Display::None` on [`SequencerCompactTrackRow`] entities
/// so the compact sequencer overview grows live (`4..=8` rows) as output tracks are wired.
pub fn sync_sequencer_compact_track_rows(
    audio_graph: Res<AudioGraph>,
    mut q_rows: Query<(Entity, &SequencerCompactTrackRow, &mut Node)>,
    added_rows: Query<(), Added<SequencerCompactTrackRow>>,
    q_parent: Query<&ChildOf>,
    q_node: Query<(&NodeId, Has<NodeBypassed>, Has<NodeCollapsed>)>,
) {
    if !audio_graph.is_changed() && added_rows.is_empty() {
        return;
    }

    for (row_entity, row, mut node) in &mut q_rows {
        let Some((node_id, _, _)) = find_sequencer_node_status(row_entity, &q_parent, &q_node)
        else {
            continue;
        };
        let visible_rows = compute_compact_visible_track_rows(&audio_graph, node_id);
        let target_display = if row.track < visible_rows {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != target_display {
            node.display = target_display;
        }
    }
}

/// Resolves the backing [`audio_engine::data_model::SequencerTrack`] for compact row `row_idx`.
fn resolve_compact_track(
    seq_state: &SequencerState,
    row_idx: usize,
) -> Option<&audio_engine::data_model::SequencerTrack> {
    let resolved = resolve_sequencer_track_index(seq_state, row_idx);
    seq_state.sequencer_data.tracks.get(resolved)
}

/// Change-detection queries avoiding unnecessary per-frame scans of compact step cells.
#[derive(bevy::ecs::system::SystemParam)]
pub struct CompactVisualDirtyParams<'w, 's> {
    added_cells: Query<'w, 's, (), Added<SequencerCompactStepCell>>,
    overview_changed: Query<'w, 's, (), (With<SequencerCompactOverview>, Changed<Node>)>,
    row_changed: Query<'w, 's, (), (With<SequencerCompactTrackRow>, Changed<Node>)>,
    bypass_added: Query<'w, 's, (), Added<NodeBypassed>>,
    bypass_removed: RemovedComponents<'w, 's, NodeBypassed>,
    collapsed_added: Query<'w, 's, (), Added<NodeCollapsed>>,
    collapsed_removed: RemovedComponents<'w, 's, NodeCollapsed>,
}

impl std::fmt::Debug for CompactVisualDirtyParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompactVisualDirtyParams")
            .finish_non_exhaustive()
    }
}

fn is_compact_overview_hidden(
    start: Entity,
    q_parent: &Query<&ChildOf>,
    q_overview: &Query<&Node, With<SequencerCompactOverview>>,
) -> bool {
    let mut current = start;
    for _ in 0..MAX_ANCESTOR_DEPTH {
        if let Ok(node) = q_overview.get(current) {
            return node.display == Display::None;
        }
        if let Ok(parent) = q_parent.get(current) {
            current = parent.0;
        } else {
            break;
        }
    }
    false
}

/// Updates the mini LED step matrix inside collapsed `Universal Sequencer` nodes,
/// driven strictly by authentic `SequencerState` notes and real `Transport` playhead steps.
pub fn update_sequencer_compact_visuals(
    mut q_cells: Query<(&SequencerCompactStepCell, &mut BackgroundColor, &ChildOf)>,
    q_overview: Query<&Node, With<SequencerCompactOverview>>,
    q_track_rows: Query<
        &Node,
        (
            With<SequencerCompactTrackRow>,
            Without<SequencerCompactOverview>,
        ),
    >,
    ctx: StepVisualContext,
    mut dirty: CompactVisualDirtyParams,
    mut last_playhead_tick: Local<Option<Option<i64>>>,
) {
    if q_cells.is_empty() {
        return;
    }

    let current_tick = active_transport_base_step(ctx.transport.as_deref());
    let playhead_changed = *last_playhead_tick != Some(current_tick);
    let bypass_or_collapse_changed = !dirty.bypass_added.is_empty()
        || !dirty.bypass_removed.is_empty()
        || !dirty.collapsed_added.is_empty()
        || !dirty.collapsed_removed.is_empty();
    let needs_update = playhead_changed
        || ctx.state.is_changed()
        || !dirty.added_cells.is_empty()
        || !dirty.overview_changed.is_empty()
        || !dirty.row_changed.is_empty()
        || bypass_or_collapse_changed;

    for _ in dirty.bypass_removed.read() {}
    for _ in dirty.collapsed_removed.read() {}

    if !needs_update {
        return;
    }
    *last_playhead_tick = Some(current_tick);

    for (cell, mut bg, parent) in &mut q_cells {
        if q_track_rows
            .get(parent.0)
            .is_ok_and(|row_node| row_node.display == Display::None)
            || is_compact_overview_hidden(parent.0, &ctx.q_parent, &q_overview)
        {
            continue;
        }

        let Some((node_id, is_bypassed, is_header_collapsed)) =
            find_sequencer_node_status(parent.0, &ctx.q_parent, &ctx.q_node)
        else {
            if bg.0 != COMPACT_STEP_INACTIVE_BG {
                bg.0 = COMPACT_STEP_INACTIVE_BG;
            }
            continue;
        };
        if is_header_collapsed {
            continue;
        }

        let seq_opt = ctx
            .state
            .nodes
            .get(&node_id.0)
            .and_then(|nd| nd.state.as_any().downcast_ref::<SequencerState>());

        let (is_active, playhead_col, in_range) = if let Some(seq_state) = seq_opt {
            let track_opt = resolve_compact_track(seq_state, cell.track);
            let pattern_opt =
                track_opt.and_then(|tr| tr.patterns.get(seq_state.current_pattern_index));
            let pat_len = pattern_opt.map_or(COMPACT_STEP_COUNT, |p| p.length.max(1));
            let within = cell.step < pat_len;
            let muted = track_opt.is_some_and(|tr| tr.muted);
            let active = within
                && pattern_opt.is_some_and(|pattern| {
                    !muted
                        && pattern.active_notes().iter().any(|n| {
                            n.trigger
                                && (n.step - usize_to_f32(cell.step)).abs() < STEP_MATCH_EPSILON
                        })
                });
            let ph = if muted {
                None
            } else {
                resolve_pattern_playhead(ctx.transport.as_deref(), is_bypassed, pattern_opt, None)
                    .map(|s| s % COMPACT_STEP_COUNT)
            };
            (active, ph, within)
        } else {
            (false, None, true)
        };

        let is_playhead = in_range && playhead_col == Some(cell.step);
        let accent = compact_track_accent(cell.track);
        let target = if in_range {
            match (is_active, is_playhead) {
                (true, true) => PLAYHEAD_HIGHLIGHT_COLOR,
                (true, false) => accent,
                (false, true) => accent.with_alpha(COMPACT_PLAYHEAD_EMPTY_ALPHA),
                (false, false) => COMPACT_STEP_INACTIVE_BG,
            }
        } else {
            COMPACT_STEP_BEYOND_LENGTH_BG
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }
}
