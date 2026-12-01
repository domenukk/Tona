//! Visual synchronization systems for `Universal Sequencer`.
//!
//! - `step_grid`: expanded multi-track step grid, automation lane, and playhead highlight.
//! - `compact`: collapsed 4x16 mini step matrix with authentic track state and playhead.
//! - `controls`: transport row buttons, BPM readout, length selectors, and interactive groove knob.

mod automation;
mod compact;
mod controls;
mod grid_layout;
mod step_grid;

use audio_engine::data_model::{Pattern, PlaybackDirection, SequencerState};
pub use automation::{update_automation_bar_visuals, update_automation_lane};
use bevy::prelude::*;
pub use compact::{
    SequencerDivisionPreset, SequencerRhythmPresetButton, handle_compact_sequencer_interactions,
    sync_sequencer_compact_track_rows, update_sequencer_compact_visuals,
};
pub use controls::{
    handle_groove_drag, handle_groove_motion, update_bpm_display, update_groove_knob_visuals,
    update_length_button_visuals, update_pattern_button_visuals, update_track_button_visuals,
    update_view_mode_button_visuals,
};
pub use grid_layout::update_sequencer_grid;
pub use step_grid::update_step_button_visuals;

use super::utils::usize_to_f32;
use crate::{
    audio::{graph::NodeId, music::Transport},
    ui::widgets::{blocks_lens::NodeBypassed, node::NodeCollapsed},
};

/// Maximum ancestor traversal depth when locating parent sequencer/node components.
pub(super) const MAX_ANCESTOR_DEPTH: usize = 12;
/// Number of steps per beat (1/16th notes per quarter-note beat).
pub const STEPS_PER_BEAT: usize = 4;
/// Number of steps per beat as `f64` for drift-free transport beat conversion.
const STEPS_PER_BEAT_F64: f64 = 4.0;
/// Extra right margin inserted between 4-step beat groups (`[0 1 2 3]  [4 5 6 7]`).
pub(super) const BEAT_MARGIN_PX: f32 = 4.0;
/// Number of columns displayed in the collapsed compact step overview.
pub(super) const COMPACT_STEP_COUNT: usize = 16;
/// Default step grid length when not overridden.
pub(super) const DEFAULT_GRID_STEP_COUNT: usize = 16;
/// Epsilon for matching floating-point step positions to discrete grid columns.
pub(super) const STEP_MATCH_EPSILON: f32 = 0.01;
/// Minimum sanitized pattern `time_division` preventing division by zero.
const MIN_TIME_DIVISION: f32 = 0.0625;
/// Golden-ratio multiplier used to deterministically hash `Random`/`Drunk` visual step positions.
const DETERMINISTIC_STEP_HASH_MULT: u64 = 0x9E37_79B9_7F4A_7C15;
/// Bit shift applied after deterministic step hashing.
const DETERMINISTIC_STEP_HASH_SHIFT: u32 = 32;

/// Number of rotating studio track accent colors.
const TRACK_ACCENT_PALETTE_LEN: usize = 4;
/// Crisp warm highlight border/fill color for the live transport playhead step.
pub(super) const PLAYHEAD_HIGHLIGHT_COLOR: Color = Color::srgb(0.97, 0.94, 0.86);
/// Subtle illuminated background for an empty step currently under the transport playhead.
pub(super) const PLAYHEAD_EMPTY_STEP_BG: Color = Color::srgb(0.16, 0.18, 0.23);

/// Returns the beat-boundary right margin for `step` inside a row of length `row_end`:
/// adds a clean visual gap strictly BETWEEN 4-step beat groups
/// (`[0 1 2 3]  [4 5 6 7]  [8 9 10 11]  [12 13 14 15]`).
#[must_use]
pub const fn beat_margin_for_step(step: usize, row_end: usize) -> Val {
    let next = step + 1;
    if next.is_multiple_of(STEPS_PER_BEAT) && next < row_end {
        Val::Px(BEAT_MARGIN_PX)
    } else {
        Val::Px(0.0)
    }
}

/// Returns the warm hardware-studio track accent color for `track`.
#[must_use]
pub(crate) const fn compact_track_accent(track: usize) -> Color {
    match track % TRACK_ACCENT_PALETTE_LEN {
        0 => Color::srgb(0.24, 0.86, 0.60), // Studio Mint (Drums)
        1 => Color::srgb(0.28, 0.78, 0.94), // Sky Cyan (Synth 1)
        2 => Color::srgb(0.72, 0.52, 0.94), // Soft Violet (Synth 2)
        _ => Color::srgb(0.96, 0.72, 0.26), // Warm Amber (Synth 3)
    }
}

/// Returns the active 16th-note transport tick when playing (`None` when stopped/absent).
#[must_use]
pub(super) fn active_transport_base_step(transport: Option<&Transport>) -> Option<i64> {
    let t = transport?;
    if !t.is_playing {
        return None;
    }
    if t.position_beats.is_finite() && t.position_beats != 0.0 {
        Some((t.position_beats * STEPS_PER_BEAT_F64).floor() as i64)
    } else {
        Some(t.current_step as i64)
    }
}

/// Computes the transport-synced playhead step index in `0..step_count` for a track.
///
/// Honors `time_division`, `offset`, and [`PlaybackDirection`] (`Forward`, `Backward`,
/// `PingPong`). Returns `None` when stopped, bypassed, or `step_count == 0`.
#[must_use]
pub fn compute_track_playhead_step(
    transport: Option<&Transport>,
    is_bypassed: bool,
    step_count: usize,
    time_division: f32,
    direction: PlaybackDirection,
    offset: usize,
) -> Option<usize> {
    if is_bypassed || step_count == 0 {
        return None;
    }
    let t = transport?;
    if !t.is_playing {
        return None;
    }

    let safe_div = if time_division.is_finite() && time_division >= MIN_TIME_DIVISION {
        f64::from(time_division)
    } else {
        1.0
    };
    let raw_sixteenths = if t.position_beats.is_finite() && t.position_beats != 0.0 {
        t.position_beats * STEPS_PER_BEAT_F64
    } else {
        t.current_step as f64
    };
    let abs_step = (raw_sixteenths * safe_div).floor() as i64;
    Some(wrap_step_for_direction(
        abs_step, step_count, direction, offset,
    ))
}

/// Pure directional wrap mapping an absolute step index into `0..step_count`.
#[must_use]
pub const fn wrap_step_for_direction(
    abs_step: i64,
    step_count: usize,
    direction: PlaybackDirection,
    offset: usize,
) -> usize {
    if step_count <= 1 {
        return 0;
    }
    let len_i64 = step_count as i64;
    let offset_i64 = (offset % step_count) as i64;
    match direction {
        PlaybackDirection::Forward => (abs_step + offset_i64).rem_euclid(len_i64) as usize,
        PlaybackDirection::Backward => {
            (len_i64 - 1 - abs_step.rem_euclid(len_i64) + offset_i64).rem_euclid(len_i64) as usize
        }
        PlaybackDirection::PingPong => {
            let cycle = ((step_count * 2) - 2) as i64;
            let pos = (abs_step + offset_i64).rem_euclid(cycle);
            let folded = if pos < len_i64 { pos } else { cycle - pos } as usize;
            let max_idx = step_count - 1;
            if folded < max_idx { folded } else { max_idx }
        }
        PlaybackDirection::Random | PlaybackDirection::Drunk => {
            let mixed = abs_step
                .cast_unsigned()
                .wrapping_add(offset as u64)
                .wrapping_mul(DETERMINISTIC_STEP_HASH_MULT);
            ((mixed >> DETERMINISTIC_STEP_HASH_SHIFT) as usize) % step_count
        }
    }
}

/// Resolves the playhead step for `pattern` within `fallback_len` (`16`/`32`/`64`).
#[must_use]
pub(super) fn resolve_pattern_playhead(
    transport: Option<&Transport>,
    is_bypassed: bool,
    pattern: Option<&Pattern>,
    grid_len_opt: Option<usize>,
) -> Option<usize> {
    let effective_len = match (pattern, grid_len_opt) {
        (Some(pat), Some(grid_len)) if grid_len > 0 => {
            let pat_len = pat.length.max(1);
            let default_pat_len = audio_engine::data_model::default_pattern_length();
            if pat_len < grid_len && pat_len != default_pat_len {
                pat_len
            } else {
                grid_len
            }
        }
        (Some(pat), _) => pat.length.max(1),
        (None, Some(grid_len)) => grid_len.max(1),
        (None, None) => DEFAULT_GRID_STEP_COUNT,
    };
    let (div, dir, offset) = pattern.map_or((1.0, PlaybackDirection::Forward, 0), |p| {
        (p.time_division, p.playback_direction, p.offset)
    });
    compute_track_playhead_step(transport, is_bypassed, effective_len, div, dir, offset)
}

/// Walks up the UI hierarchy to locate the owning node entity, its [`NodeId`], bypass, and collapse state.
#[must_use]
pub(super) fn find_sequencer_node_status(
    start: Entity,
    q_parent: &Query<&ChildOf>,
    q_node: &Query<(&NodeId, Has<NodeBypassed>, Has<NodeCollapsed>)>,
) -> Option<(NodeId, bool, bool)> {
    let mut current = start;
    for _ in 0..MAX_ANCESTOR_DEPTH {
        if let Ok((node_id, bypassed, collapsed)) = q_node.get(current) {
            return Some((*node_id, bypassed, collapsed));
        }
        if let Ok(parent) = q_parent.get(current) {
            current = parent.0;
        } else {
            break;
        }
    }
    None
}

/// Canonical `SequencerNode` track index offset where `midi_synth_0..2` tracks live (`8..=10`).
pub const CANONICAL_SYNTH_TRACK_BASE: usize = 8;
/// Highest 0-based synth lane row (`1..=7`) eligible for canonical `8..=14` synth fallback.
const CANONICAL_SYNTH_ROW_MAX: usize = CANONICAL_SYNTH_TRACK_BASE - 1;

/// Resolves the effective backing track index in `seq_state` for UI row `row_idx`.
///
/// Presets wiring legacy `midi_synth_0..2` ports store synth patterns at canonical tracks
/// `8..=10` while tracks `1..=3` are empty; direct `0..3` patterns/tests remain unchanged.
#[must_use]
pub fn resolve_sequencer_track_index(seq_state: &SequencerState, row_idx: usize) -> usize {
    if row_idx == 0 || row_idx > CANONICAL_SYNTH_ROW_MAX {
        return row_idx;
    }
    let pat_idx = seq_state.current_pattern_index;
    let tracks = &seq_state.sequencer_data.tracks;
    let has_triggers = |idx: usize| -> bool {
        tracks
            .get(idx)
            .and_then(|tr| tr.patterns.get(pat_idx))
            .is_some_and(|p| p.active_notes().iter().any(|n| n.trigger))
    };
    if has_triggers(row_idx) {
        return row_idx;
    }
    let synth_idx = CANONICAL_SYNTH_TRACK_BASE + (row_idx - 1);
    if has_triggers(synth_idx) {
        synth_idx
    } else {
        row_idx
    }
}

/// Returns live output intensity (`0.0..=1.0`) for a `Universal Sequencer` output pin.
#[must_use]
pub(crate) fn sequencer_pin_live_activity(
    seq_state: &SequencerState,
    pin: &str,
    transport: &Transport,
) -> f32 {
    if !transport.is_playing {
        return 0.0;
    }
    let tracks = &seq_state.sequencer_data.tracks;
    if tracks.is_empty() {
        return 0.0;
    }
    let any_solo = tracks.iter().any(|t| t.soloed);
    let pat_idx = seq_state.current_pattern_index;

    let check_track = |track_idx: usize, is_cv1: bool, is_cv2: bool| -> f32 {
        let Some(track) = tracks.get(track_idx) else {
            return 0.0;
        };
        if track.muted || (any_solo && !track.soloed) {
            return 0.0;
        }
        let Some(pattern) = track.patterns.get(pat_idx) else {
            return 0.0;
        };
        let Some(step) = resolve_pattern_playhead(Some(transport), false, Some(pattern), None)
        else {
            return 0.0;
        };
        let step_f = usize_to_f32(step);
        let mut level = 0.0f32;
        for note in pattern.active_notes() {
            if (note.step - step_f).abs() < STEP_MATCH_EPSILON {
                let v = if is_cv1 {
                    note.cv1
                } else if is_cv2 {
                    note.cv2
                } else if note.trigger {
                    note.velocity.max(0.25)
                } else {
                    0.0
                };
                if v.is_finite() {
                    level = level.max(v.clamp(0.0, 1.0));
                }
            }
        }
        level
    };

    if pin == super::ports::EVENTS_PORT_NAME {
        let mut best = 0.0f32;
        for idx in 0..tracks.len() {
            best = best.max(check_track(idx, false, false));
        }
        return best;
    }

    let parse_suffix = |rest: &str| -> Option<usize> {
        match rest.parse::<usize>() {
            Ok(idx) => Some(idx),
            Err(err) => {
                debug!("Ignoring non-numeric sequencer pin suffix '{rest}': {err}");
                None
            }
        }
    };

    if let Some(rest) = pin.strip_prefix(super::ports::CV1_OUT_PORT_PREFIX) {
        return parse_suffix(rest).map_or(0.0, |idx| check_track(idx, true, false));
    }
    if let Some(rest) = pin.strip_prefix(super::ports::CV2_OUT_PORT_PREFIX) {
        return parse_suffix(rest).map_or(0.0, |idx| check_track(idx, false, true));
    }
    if let Some(rest) = pin.strip_prefix(super::ports::MIDI_SYNTH_PORT_PREFIX) {
        return parse_suffix(rest).map_or(0.0, |idx| {
            let canonical = check_track(CANONICAL_SYNTH_TRACK_BASE + idx, false, false);
            if canonical > 0.0 {
                canonical
            } else {
                check_track(idx + 1, false, false)
            }
        });
    }
    for prefix in [
        super::ports::MIDI_OUT_PORT_PREFIX,
        super::ports::MIDI_DRUMS_PORT_PREFIX,
    ] {
        if let Some(rest) = pin.strip_prefix(prefix) {
            return parse_suffix(rest).map_or(0.0, |idx| check_track(idx, false, false));
        }
    }
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_beat_margin_sits_cleanly_between_four_step_groups() {
        // In a 16-step row, gaps appear strictly after steps 3, 7, 11 (never step 0 or step 15).
        for s in 0..16 {
            let expected = if matches!(s, 3 | 7 | 11) {
                Val::Px(BEAT_MARGIN_PX)
            } else {
                Val::Px(0.0)
            };
            assert_eq!(beat_margin_for_step(s, 16), expected, "step {s}");
        }
        // In a 32-step row, step 15 also gets a beat gap while step 31 does not.
        assert_eq!(beat_margin_for_step(15, 32), Val::Px(BEAT_MARGIN_PX));
        assert_eq!(beat_margin_for_step(31, 32), Val::Px(0.0));
    }

    #[test]
    fn test_compute_track_playhead_step_transport_loop_and_directions() {
        let mut t = Transport {
            is_playing: false,
            position_beats: 1.25,
            ..Default::default()
        };
        // Stopped -> no moving playhead
        assert_eq!(
            compute_track_playhead_step(Some(&t), false, 16, 1.0, PlaybackDirection::Forward, 0),
            None
        );

        // Playing at beat 4.0 (step 16) wraps seamlessly back to step 0 on 16-step track and step 16 on 32-step track.
        t.is_playing = true;
        t.position_beats = 4.0;
        assert_eq!(
            compute_track_playhead_step(Some(&t), false, 16, 1.0, PlaybackDirection::Forward, 0),
            Some(0)
        );
        assert_eq!(
            compute_track_playhead_step(Some(&t), false, 32, 1.0, PlaybackDirection::Forward, 0),
            Some(16)
        );
        // Bypassed -> suppressed
        assert_eq!(
            compute_track_playhead_step(Some(&t), true, 16, 1.0, PlaybackDirection::Forward, 0),
            None
        );

        // Backward 4-step cycle: 3, 2, 1, 0, 3
        let back: Vec<usize> = (0..5)
            .map(|s| wrap_step_for_direction(s, 4, PlaybackDirection::Backward, 0))
            .collect();
        assert_eq!(back, vec![3, 2, 1, 0, 3]);

        // PingPong 4-step cycle: 0, 1, 2, 3, 2, 1, 0, 1
        let ping: Vec<usize> = (0..8)
            .map(|s| wrap_step_for_direction(s, 4, PlaybackDirection::PingPong, 0))
            .collect();
        assert_eq!(ping, vec![0, 1, 2, 3, 2, 1, 0, 1]);

        // Triplet 1/8T (`time_division = 0.75`, `length = 12`): 3 triplet steps per beat,
        // wrapping cleanly back to step 0 at beat 4.0!
        let mut triplet_steps = Vec::new();
        for beat in [0.0, 1.0, 2.0, 3.0, 4.0] {
            t.position_beats = beat;
            triplet_steps.push(
                compute_track_playhead_step(
                    Some(&t),
                    false,
                    12,
                    0.75,
                    PlaybackDirection::Forward,
                    0,
                )
                .expect("playing"),
            );
        }
        assert_eq!(triplet_steps, vec![0, 3, 6, 9, 0]);
    }

    #[test]
    fn test_resolve_sequencer_track_index_canonical_synth_and_direct_tracks() {
        let mut seq = SequencerState::default();
        // Empty default state keeps direct 0..=3 mapping for standard step edits & tests.
        for r in 0..4 {
            assert_eq!(resolve_sequencer_track_index(&seq, r), r);
        }

        // Populate canonical synth tracks 8, 9, 10 while leaving 1..=3 empty.
        for synth_track in [8usize, 9, 10] {
            seq.sequencer_data.tracks[synth_track].patterns[0].add_note(
                audio_engine::data_model::NoteEvent {
                    step: 0.0,
                    trigger: true,
                    velocity: 0.8,
                    duration: 1.0,
                    note: 60,
                    ..Default::default()
                },
            );
        }
        assert_eq!(resolve_sequencer_track_index(&seq, 0), 0);
        assert_eq!(resolve_sequencer_track_index(&seq, 1), 8);
        assert_eq!(resolve_sequencer_track_index(&seq, 2), 9);
        assert_eq!(resolve_sequencer_track_index(&seq, 3), 10);

        // Once direct track 1 carries its own note, direct index 1 takes precedence.
        seq.sequencer_data.tracks[1].patterns[0].add_note(audio_engine::data_model::NoteEvent {
            step: 4.0,
            trigger: true,
            velocity: 0.9,
            duration: 1.0,
            note: 64,
            ..Default::default()
        });
        assert_eq!(resolve_sequencer_track_index(&seq, 1), 1);
    }
}
