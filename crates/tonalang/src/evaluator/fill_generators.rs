//! OP-XY & Teenage Engineering KO II-inspired Turnaround Fill Generators.
//!
//! Smart, genre-aware drum and melodic fill macros:
//! - `fill(every: 4.bars)` / `fill("x*4 x*8", every: 4.bars)`: Automatic turnaround fills.
//! - `fill_roll(every: 4.bars, div: 1/32, accel: true)`: Accelerating build roll at turnaround bar.
//! - `snare_fill(every: 4.bars)`: Syncopated snare / clap turnaround flams and triplets.
//! - `kick_fill(every: 4.bars)`: Double kick stutter turnaround.
//! - `hihat_fill(every: 2.bars)`: 32nd-note ratchet bursts and open-hat chokes.
//! - `pickup(notes, step)`: Melodic or rhythmic upbeat anacrusis before bar 1.
//! - `break(every: 8.bars, dur: 1.bar)`: Drop-out turnaround break.

use alloc::vec::Vec;

use crate::{
    evaluator::{
        constants::{DEFAULT_VELOCITY, PARAM_DURATION_BEATS},
        rhythm_macros::{
            resolve_target_drum_note, schedule_snare_roll, schedule_step_pattern_string,
        },
        values::parse_musical_division,
    },
    types::ScheduledEvent,
};

/// Turnaround-fill placement/timing knobs for [`schedule_turnaround_fill`].
#[derive(Debug, Clone, Copy)]
pub struct FillSpec {
    pub every_bars: f64,
    pub fill_dur_beats: f64,
    pub velocity: f64,
    pub loop_offset: f64,
    pub total_section_dur: f64,
}

/// Accelerating-roll placement/timing knobs for [`schedule_accelerating_fill_roll`].
#[derive(Debug, Clone, Copy)]
pub struct RollFillSpec {
    pub every_bars: f64,
    pub hits: usize,
    pub roll_dur_beats: f64,
    pub accel: bool,
    pub velocity: f64,
    pub loop_offset: f64,
    pub total_section_dur: f64,
}

/// Schedules a custom or generative pattern fill at turnaround points (e.g. every 4 or 8 bars).
pub fn schedule_turnaround_fill(
    target_id: &str,
    pattern: Option<&str>,
    spec: FillSpec,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let FillSpec {
        every_bars,
        fill_dur_beats,
        velocity,
        loop_offset: current_loop_offset,
        total_section_dur,
    } = spec;
    let interval_beats = (every_bars * 4.0).max(4.0);
    let fill_dur = fill_dur_beats.clamp(0.5, interval_beats);
    let occurrences = (total_section_dur / interval_beats).ceil() as usize;

    let fill_pattern = pattern.unwrap_or("[x*2 .] [x*2 x*2] [x*4] [x*8]");

    for i in 1..=occurrences {
        let turnaround_bar_end = current_loop_offset + (i as f64) * interval_beats;
        let fill_start = turnaround_bar_end - fill_dur;

        if fill_start < current_loop_offset + total_section_dur && fill_start >= current_loop_offset
        {
            schedule_step_pattern_string(
                target_id,
                fill_pattern,
                crate::evaluator::rhythm_macros::StepPatternSpec {
                    default_root_midi: resolve_target_drum_note(target_id),
                    duration_beats: fill_dur,
                    velocity,
                    repeat_override: Some(1),
                    stretch_mode: true,
                    loop_offset: fill_start,
                },
                events,
                max_duration,
            );
        }
    }
}

/// Schedules accelerating drum roll fills at turnaround points.
pub fn schedule_accelerating_fill_roll(
    target_id: &str,
    spec: RollFillSpec,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let RollFillSpec {
        every_bars,
        hits,
        roll_dur_beats,
        accel,
        velocity,
        loop_offset: current_loop_offset,
        total_section_dur,
    } = spec;
    let interval_beats = (every_bars * 4.0).max(4.0);
    let roll_dur = roll_dur_beats.clamp(0.5, interval_beats);
    let occurrences = (total_section_dur / interval_beats).ceil() as usize;

    for i in 1..=occurrences {
        let turnaround_bar_end = current_loop_offset + (i as f64) * interval_beats;
        let roll_start = turnaround_bar_end - roll_dur;

        if roll_start < current_loop_offset + total_section_dur && roll_start >= current_loop_offset
        {
            schedule_snare_roll(
                target_id,
                crate::evaluator::rhythm_macros::RollSpec {
                    hits: hits.max(4),
                    roll_dur,
                    accel,
                    velocity,
                    loop_offset: roll_start,
                },
                events,
                max_duration,
            );
        }
    }
}

/// Schedules a dynamic snare turnaround fill.
pub fn schedule_snare_fill(
    target_id: &str,
    every_bars: f64,
    velocity: f64,
    current_loop_offset: f64,
    total_section_dur: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    schedule_turnaround_fill(
        target_id,
        Some(". . [x x] [x*4]"),
        FillSpec {
            every_bars,
            fill_dur_beats: 2.0,
            velocity,
            loop_offset: current_loop_offset,
            total_section_dur,
        },
        events,
        max_duration,
    );
}

/// Schedules a punchy double-kick turnaround stutter.
pub fn schedule_kick_fill(
    target_id: &str,
    every_bars: f64,
    velocity: f64,
    current_loop_offset: f64,
    total_section_dur: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    schedule_turnaround_fill(
        target_id,
        Some("x . [x x] [x*4]"),
        FillSpec {
            every_bars,
            fill_dur_beats: 2.0,
            velocity,
            loop_offset: current_loop_offset,
            total_section_dur,
        },
        events,
        max_duration,
    );
}

/// Schedules a rapid 32nd-note hi-hat ratchet fill.
pub fn schedule_hihat_fill(
    target_id: &str,
    every_bars: f64,
    velocity: f64,
    current_loop_offset: f64,
    total_section_dur: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    schedule_turnaround_fill(
        target_id,
        Some("[x*4] [x*8]"),
        FillSpec {
            every_bars,
            fill_dur_beats: 1.0,
            velocity,
            loop_offset: current_loop_offset,
            total_section_dur,
        },
        events,
        max_duration,
    );
}

/// Schedules pickup notes (anacrusis) leading directly into the downbeat (beat 0 / bar 1).
pub fn schedule_pickup(
    target_id: &str,
    notes: &[f64],
    raw_step: f64,
    velocity: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    if notes.is_empty() {
        return;
    }

    let step_dur = parse_musical_division(raw_step);
    let total_pickup_dur = (notes.len() as f64) * step_dur;
    let start_time = current_loop_offset - total_pickup_dur;

    for (i, &midi_note) in notes.iter().enumerate() {
        let event_time = start_time + (i as f64) * step_dur;
        crate::evaluator::events_scheduling::schedule_note_on(
            target_id,
            event_time,
            crate::evaluator::events_scheduling::NoteSpec {
                note: midi_note,
                duration_beats: step_dur * DEFAULT_VELOCITY,
                velocity,
            },
            None,
            events,
            max_duration,
        );
    }

    *max_duration = max_duration.max(start_time + total_pickup_dur);
}

/// Schedules a drop-out turnaround break (solos drums or creates silent tension gap).
pub fn schedule_break(
    target_id: &str,
    every_bars: f64,
    break_dur_beats: f64,
    current_loop_offset: f64,
    total_section_dur: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let interval_beats = (every_bars * 4.0).max(4.0);
    let break_dur = break_dur_beats.clamp(0.5, interval_beats);
    let occurrences = (total_section_dur / interval_beats).ceil() as usize;

    for i in 1..=occurrences {
        let turnaround_bar_end = current_loop_offset + (i as f64) * interval_beats;
        let break_start = turnaround_bar_end - break_dur;

        if break_start < current_loop_offset + total_section_dur
            && break_start >= current_loop_offset
        {
            // Truncate any preceding sustained note extending into the break window
            for e in events.iter_mut() {
                if e.target_id == target_id
                    && e.time_in_beats < break_start
                    && let Some(dur_val) = e.params.get_mut(PARAM_DURATION_BEATS)
                    && let Some(dur) = dur_val.as_f64()
                    && e.time_in_beats + dur > break_start
                {
                    *dur_val = serde_json::json!((break_start - e.time_in_beats).max(0.01));
                }
            }

            // Mute events on target during the break interval
            events.retain(|e| {
                if e.target_id == target_id {
                    !(e.time_in_beats >= break_start && e.time_in_beats < turnaround_bar_end)
                } else {
                    true
                }
            });
        }
    }

    *max_duration = max_duration.max(current_loop_offset + total_section_dur);
}
