//! Rhythm generation, euclidean patterns, step sequencing, and musical macro expansion.

use alloc::{string::ToString, vec::Vec};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        constants::{
            DEFAULT_VELOCITY, NODE_CLAP, NODE_PERC, NODE_SNARE, NODE_TOM, PARAM_ACCENT,
            PARAM_SLIDE, PARAM_TYPE_CRASH, PARAM_TYPE_RIDE, SHORT_GATE,
        },
        events_scheduling::schedule_note_on,
        values::parse_musical_division,
    },
    theory::{generate_euclidean_rhythm, parse_pitch_step_pattern},
    types::ScheduledEvent,
};

/// Timing knobs for [`schedule_every_division`].
#[derive(Debug, Clone, Copy)]
pub struct DivisionSpec {
    pub raw_div: f64,
    pub duration_beats: f64,
    pub velocity: f64,
    pub loop_offset: f64,
    pub time_scale: f64,
}

/// Timing knobs for [`schedule_hits_on_beats`].
#[derive(Debug, Clone, Copy)]
pub struct BeatsSpec {
    pub duration_beats: f64,
    pub velocity: f64,
    pub loop_offset: f64,
    pub time_scale: f64,
}

/// Timing knobs for [`schedule_snare_roll`].
#[derive(Debug, Clone, Copy)]
pub struct RollSpec {
    pub hits: usize,
    pub roll_dur: f64,
    pub accel: bool,
    pub velocity: f64,
    pub loop_offset: f64,
}

/// Timing knobs for [`schedule_euclidean`].
#[derive(Debug, Clone, Copy)]
pub struct EuclidSpec {
    pub hits: usize,
    pub steps: usize,
    pub duration_beats: f64,
    pub velocity: f64,
    pub loop_offset: f64,
}

/// Timing knobs for [`schedule_step_pattern_string`].
#[derive(Debug, Clone, Copy)]
pub struct StepPatternSpec {
    pub default_root_midi: f64,
    pub duration_beats: f64,
    pub velocity: f64,
    pub repeat_override: Option<usize>,
    pub stretch_mode: bool,
    pub loop_offset: f64,
}

/// Resolves the canonical drum note for a given instrument target name.
#[must_use]
pub fn resolve_target_drum_note(target_id: &str) -> f64 {
    if let Some(note) = crate::theory::drum_voice_note(target_id) {
        return f64::from(note);
    }
    let lower = target_id.to_ascii_lowercase();
    if lower.contains(NODE_SNARE) || lower.contains("sd") {
        38.0
    } else if lower.contains(NODE_CLAP) || lower.contains("cp") {
        39.0
    } else if lower.contains("open") || lower.contains("hat_o") || lower.contains("oh") {
        46.0
    } else if lower.contains("hat")
        || lower.contains("hh")
        || lower.contains("ch")
        || lower.contains("shaker")
    {
        42.0
    } else if lower.contains(NODE_TOM) {
        45.0
    } else if lower.contains(PARAM_TYPE_CRASH) || lower.contains("splash") {
        49.0
    } else if lower.contains(PARAM_TYPE_RIDE) {
        51.0
    } else if lower.contains("rim") || lower.contains(NODE_PERC) {
        37.0
    } else {
        36.0
    }
}

/// Schedules four-on-the-floor kick pattern.
pub fn schedule_four_on_floor(
    target_id: &str,
    duration_beats: f64,
    velocity: f64,
    current_loop_offset: f64,
    current_time_scale: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let note = resolve_target_drum_note(target_id);
    let bar_len = 4.0 / current_time_scale;
    let bar_count = (duration_beats / bar_len).ceil() as usize;
    for bar in 0..bar_count {
        for beat in 0..4 {
            let event_time =
                current_loop_offset + (bar as f64) * bar_len + (beat as f64) / current_time_scale;
            if event_time < current_loop_offset + duration_beats {
                schedule_note_on(
                    target_id,
                    event_time,
                    crate::evaluator::events_scheduling::NoteSpec {
                        note,
                        duration_beats: 0.5 / current_time_scale,
                        velocity,
                    },
                    None,
                    events,
                    max_duration,
                );
            }
        }
    }
    *max_duration = max_duration.max(current_loop_offset + duration_beats);
}

/// Schedules offbeat open-hat pattern.
pub fn schedule_offbeats(
    target_id: &str,
    duration_beats: f64,
    velocity: f64,
    current_loop_offset: f64,
    current_time_scale: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let resolved = resolve_target_drum_note(target_id);
    let note = if (resolved - 36.0).abs() < f64::EPSILON {
        46.0
    } else {
        resolved
    };
    let bar_len = 4.0 / current_time_scale;
    let bar_count = (duration_beats / bar_len).ceil() as usize;
    for bar in 0..bar_count {
        for beat in 0..4 {
            let event_time = current_loop_offset
                + (bar as f64) * bar_len
                + ((beat as f64) + 0.5) / current_time_scale;
            if event_time < current_loop_offset + duration_beats {
                schedule_note_on(
                    target_id,
                    event_time,
                    crate::evaluator::events_scheduling::NoteSpec {
                        note,
                        duration_beats: 0.4 / current_time_scale,
                        velocity,
                    },
                    None,
                    events,
                    max_duration,
                );
            }
        }
    }
    *max_duration = max_duration.max(current_loop_offset + duration_beats);
}

/// Schedules rhythmic division hits (`every(1/16)`, `16ths`, `8ths`).
pub fn schedule_every_division(
    target_id: &str,
    spec: DivisionSpec,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let DivisionSpec {
        raw_div,
        duration_beats,
        velocity,
        loop_offset: current_loop_offset,
        time_scale: current_time_scale,
    } = spec;
    let resolved = resolve_target_drum_note(target_id);
    let note = if (resolved - 36.0).abs() < f64::EPSILON {
        42.0
    } else {
        resolved
    };
    let step_dur = parse_musical_division(raw_div) / current_time_scale;
    let hit_count = (duration_beats / step_dur).round() as usize;
    for i in 0..hit_count {
        let event_time = current_loop_offset + (i as f64) * step_dur;
        schedule_note_on(
            target_id,
            event_time,
            crate::evaluator::events_scheduling::NoteSpec {
                note,
                duration_beats: step_dur * SHORT_GATE,
                velocity,
            },
            None,
            events,
            max_duration,
        );
    }
    *max_duration = max_duration.max(current_loop_offset + duration_beats);
}

/// Schedules hits on specific beats in a bar (`on(2, 4)`, `backbeat`).
pub fn schedule_hits_on_beats(
    target_id: &str,
    beat_offsets: &[f64],
    spec: BeatsSpec,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let BeatsSpec {
        duration_beats,
        velocity,
        loop_offset: current_loop_offset,
        time_scale: current_time_scale,
    } = spec;
    let note = resolve_target_drum_note(target_id);
    let bar_len = 4.0 / current_time_scale;
    let bar_count = (duration_beats / bar_len).ceil() as usize;
    for bar in 0..bar_count {
        for &b in beat_offsets {
            let beat_in_bar = if b >= 1.0 {
                (b - 1.0) / current_time_scale
            } else {
                b / current_time_scale
            };
            let event_time = current_loop_offset + (bar as f64) * bar_len + beat_in_bar;
            if event_time < current_loop_offset + duration_beats {
                schedule_note_on(
                    target_id,
                    event_time,
                    crate::evaluator::events_scheduling::NoteSpec {
                        note,
                        duration_beats: 0.5 / current_time_scale,
                        velocity,
                    },
                    None,
                    events,
                    max_duration,
                );
            }
        }
    }
    *max_duration = max_duration.max(current_loop_offset + duration_beats);
}

/// Schedules exponential accelerating snare roll before drops.
pub fn schedule_snare_roll(
    target_id: &str,
    spec: RollSpec,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let RollSpec {
        hits,
        roll_dur,
        accel,
        velocity,
        loop_offset: current_loop_offset,
    } = spec;
    let start_offset = current_loop_offset;

    let note = resolve_target_drum_note(target_id);
    if hits == 0 || roll_dur <= 0.0 {
        return;
    }

    if accel && hits > 1 {
        // Discrete metric subdivision gear-shifts (1/8 -> 1/16 -> 1/32)
        let d1 = (roll_dur * 0.5).round().max(0.5);
        let rem = roll_dur - d1;
        let d2 = if rem >= 1.0 {
            (rem * 0.5).round().max(0.5)
        } else {
            0.0
        };
        let d3 = rem - d2;

        let (n1, n2, n3) = if d2 > 0.0 && d3 > 0.0 {
            let q = (hits / 4).max(1);
            (q, q, hits.saturating_sub(q * 2).max(1))
        } else if d2 > 0.0 {
            let half = (hits / 2).max(1);
            (half, hits.saturating_sub(half).max(1), 0)
        } else {
            (hits, 0, 0)
        };

        let stages: &[(usize, f64, f64)] = &[(n1, 0.0, d1), (n2, d1, d2), (n3, d1 + d2, d3)];

        let mut current_hit = 0;
        let total_actual_hits = n1 + n2 + n3;

        for &(count, offset, dur) in stages {
            if count == 0 || dur <= 0.0 {
                continue;
            }
            let step = dur / (count as f64);
            for i in 0..count {
                let event_time = start_offset + offset + (i as f64) * step;
                let progress = current_hit as f64 / (total_actual_hits as f64);
                let vel = (velocity * (0.40 + 0.60 * progress)).clamp(0.1, 1.0);
                schedule_note_on(
                    target_id,
                    event_time,
                    crate::evaluator::events_scheduling::NoteSpec {
                        note,
                        duration_beats: step * DEFAULT_VELOCITY,
                        velocity: vel,
                    },
                    None,
                    events,
                    max_duration,
                );
                current_hit += 1;
            }
        }
    } else {
        let step = roll_dur / (hits as f64);
        for i in 0..hits {
            let progress = i as f64 / (hits as f64);
            let event_time = start_offset + (i as f64) * step;
            let vel = (velocity * (0.40 + 0.60 * progress)).clamp(0.1, 1.0);
            schedule_note_on(
                target_id,
                event_time,
                crate::evaluator::events_scheduling::NoteSpec {
                    note,
                    duration_beats: step * DEFAULT_VELOCITY,
                    velocity: vel,
                },
                None,
                events,
                max_duration,
            );
        }
    }
    *max_duration = max_duration.max(start_offset + roll_dur);
}

/// Schedules euclidean rhythm pattern.
pub fn schedule_euclidean(
    target_id: &str,
    spec: EuclidSpec,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let EuclidSpec {
        hits,
        steps,
        duration_beats,
        velocity,
        loop_offset: current_loop_offset,
    } = spec;
    let rhythm = generate_euclidean_rhythm(hits, steps);
    let bar_duration = if steps == 16 {
        4.0
    } else if steps == 8 {
        2.0
    } else {
        4.0
    };
    let repeat_count = (duration_beats / bar_duration).round().max(1.0) as usize;
    let step_dur = bar_duration / (steps as f64);
    let target_note = resolve_target_drum_note(target_id);

    for rep in 0..repeat_count {
        let rep_offset = current_loop_offset + (rep as f64) * bar_duration;
        for (i, hit) in rhythm.iter().enumerate() {
            if *hit {
                let event_time = rep_offset + (i as f64) * step_dur;
                if event_time < current_loop_offset + duration_beats {
                    schedule_note_on(
                        target_id,
                        event_time,
                        crate::evaluator::events_scheduling::NoteSpec {
                            note: target_note,
                            duration_beats: step_dur * SHORT_GATE,
                            velocity,
                        },
                        None,
                        events,
                        max_duration,
                    );
                }
            }
        }
    }
    *max_duration = max_duration.max(current_loop_offset + duration_beats);
}

/// Schedules step sequence pattern string (e.g. `"x.x.x.x."`).
pub fn schedule_step_pattern_string(
    target_id: &str,
    pattern_str: &str,
    spec: StepPatternSpec,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let StepPatternSpec {
        default_root_midi,
        duration_beats,
        velocity,
        repeat_override,
        stretch_mode,
        loop_offset: current_loop_offset,
    } = spec;
    let steps = parse_pitch_step_pattern(pattern_str, default_root_midi);

    let (repeat_count, pattern_bar_duration) = if let Some(rep) = repeat_override {
        (rep.max(1), duration_beats)
    } else if duration_beats > 4.0 && steps.len() == 16 && !stretch_mode {
        let count = (duration_beats / 4.0).round() as usize;
        (count.max(1), 4.0)
    } else if duration_beats > 8.0 && steps.len() == 32 && !stretch_mode {
        let count = (duration_beats / 8.0).round() as usize;
        (count.max(1), 8.0)
    } else if duration_beats > 2.0 && steps.len() == 8 && !stretch_mode {
        let count = (duration_beats / 2.0).round() as usize;
        (count.max(1), 2.0)
    } else {
        (1, duration_beats)
    };

    let step_dur = pattern_bar_duration / (steps.len() as f64);

    for rep in 0..repeat_count {
        let rep_offset = current_loop_offset + (rep as f64) * pattern_bar_duration;
        for (i, step) in steps.iter().enumerate() {
            if step.active {
                let event_time = rep_offset + (i as f64) * step_dur;
                let extra = if step.slide || step.accent {
                    let mut extra_map = HashMap::with_capacity(2);
                    if step.slide {
                        extra_map.insert(PARAM_SLIDE.to_string(), serde_json::Value::Bool(true));
                    }
                    if step.accent {
                        extra_map.insert(PARAM_ACCENT.to_string(), serde_json::Value::Bool(true));
                    }
                    Some(extra_map)
                } else {
                    None
                };

                schedule_note_on(
                    target_id,
                    event_time,
                    crate::evaluator::events_scheduling::NoteSpec {
                        note: step.midi,
                        duration_beats: step_dur * 0.9,
                        velocity: step.velocity * velocity,
                    },
                    extra,
                    events,
                    max_duration,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_schedule_snare_roll_accelerando_metric_quantization() {
        let mut events = Vec::new();
        let mut max_dur = 0.0;
        schedule_snare_roll(
            "snare",
            RollSpec {
                hits: 16,
                roll_dur: 3.5,
                accel: true,
                velocity: 0.9,
                loop_offset: 0.0,
            },
            &mut events,
            &mut max_dur,
        );

        assert_eq!(events.len(), 16);
        for i in 1..events.len() {
            assert!(events[i].time_in_beats > events[i - 1].time_in_beats);
        }
        // First 4 hits are 8th notes (step = 0.5)
        assert!((events[1].time_in_beats - events[0].time_in_beats - 0.5).abs() < 1e-4);
        assert!((events[2].time_in_beats - events[1].time_in_beats - 0.5).abs() < 1e-4);
        assert!((events[3].time_in_beats - events[2].time_in_beats - 0.5).abs() < 1e-4);

        // Next 4 hits are 16th notes (step = 0.25)
        assert!((events[5].time_in_beats - events[4].time_in_beats - 0.25).abs() < 1e-4);
        assert!((events[6].time_in_beats - events[5].time_in_beats - 0.25).abs() < 1e-4);

        // Final hits are faster
        assert!(
            events[9].time_in_beats - events[8].time_in_beats
                < events[5].time_in_beats - events[4].time_in_beats
        );

        // Crescendo velocity
        let first_vel = events
            .first()
            .unwrap()
            .params
            .get("velocity")
            .unwrap()
            .as_f64()
            .unwrap();
        let last_vel = events
            .last()
            .unwrap()
            .params
            .get("velocity")
            .unwrap()
            .as_f64()
            .unwrap();
        assert!(last_vel > first_vel);
    }
}
