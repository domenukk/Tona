//! OP-XY and Teenage Engineering KO II-inspired Punch-In Performance Effects.
//!
//! Instant momentary and sequenced performance FX:
//! - `stutter` / `repeat`: Rapid micro-loops and beat repeats.
//! - `tape_stop` / `spin_down`: Turntable motor brake & tape stop deceleration.
//! - `spin_up`: Vinyl acceleration and power-on pitch rise.
//! - `dj_filter`: Bipolar -1.0 to 1.0 DJ-style lowpass / highpass filter sweeps.
//! - `wash` / `space_wash`: Highpass riser + reverb/delay ambient explosion.
//! - `freeze` / `tail_hold`: Infinite reverb/delay tail freeze.
//! - `crush` / `lofi`: Punch-in 8-bit reduction & downsampling distortion.
//! - `gate` / `tremolo` / `pumper`: Rhythmic volume chopping.
//! - `scratch`: DJ vinyl scratching modulation bursts.
//! - `sub_drop`: 808-style exponential sub-bass pitch dive.

use alloc::vec::Vec;

use crate::{
    evaluator::{
        constants::{
            CURVE_EXPONENTIAL, CURVE_LINEAR, DEFAULT_VELOCITY, PARAM_BITS, PARAM_CUTOFF,
            PARAM_DAMPING, PARAM_DOWNSAMPLE, PARAM_FEEDBACK, PARAM_GAIN, PARAM_HPF_CUTOFF,
            PARAM_MIX, PARAM_PITCH, PARAM_ROOM, SHORT_GATE,
        },
        events_scheduling::schedule_automation,
        rhythm_macros::resolve_target_drum_note,
        values::parse_musical_division,
    },
    types::ScheduledEvent,
};

/// Schedules a punch-in stutter / beat-repeat effect.
pub fn schedule_stutter(
    target_id: &str,
    rate_division: f64,
    duration_beats: f64,
    decay: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let step_dur = parse_musical_division(rate_division);
    if step_dur <= 0.0 || duration_beats <= 0.0 {
        return;
    }

    let hit_count = (duration_beats / step_dur).round().max(1.0) as usize;
    let note = resolve_target_drum_note(target_id);

    for i in 0..hit_count {
        let event_time = current_loop_offset + (i as f64) * step_dur;
        let progress = i as f64 / (hit_count as f64);
        let vel = if decay > 0.0 {
            (0.95 * (1.0 - progress * (decay * 0.6))).clamp(0.2, 1.0)
        } else {
            0.90
        };

        crate::evaluator::events_scheduling::schedule_note_on(
            target_id,
            event_time,
            crate::evaluator::events_scheduling::NoteSpec {
                note,
                duration_beats: step_dur * DEFAULT_VELOCITY,
                velocity: vel,
            },
            None,
            events,
            max_duration,
        );
    }

    *max_duration = max_duration.max(current_loop_offset + duration_beats);
}

/// Schedules an authentic tape stop / turntable brake deceleration effect.
pub fn schedule_tape_stop(
    target_id: &str,
    duration_beats: f64,
    curve: &str,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    schedule_tape_stop_with_baseline(
        target_id,
        duration_beats,
        curve,
        current_loop_offset,
        (18000.0, 1.0, true),
        events,
        max_duration,
    );
}

/// Schedules a tape stop effect using explicit baseline `(cutoff_hz, gain, restore_after)`.
pub fn schedule_tape_stop_with_baseline(
    target_id: &str,
    duration_beats: f64,
    curve: &str,
    current_loop_offset: f64,
    baseline: (f64, f64, bool),
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let (baseline_cutoff, baseline_gain, restore_after) = baseline;
    // 1. Exponential pitch glide from 1.0 down to 0.01
    schedule_automation(
        target_id,
        PARAM_PITCH,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 1.0,
            to: 0.01,
            duration_beats,
            curve,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    // 2. Frequency cutoff brake
    schedule_automation(
        target_id,
        PARAM_CUTOFF,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: baseline_cutoff,
            to: 40.0,
            duration_beats,
            curve,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    // 3. Amplitude fade-out at the very end to prevent residual hum
    schedule_automation(
        target_id,
        PARAM_GAIN,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: baseline_gain,
            to: 0.0001,
            duration_beats,
            curve: CURVE_EXPONENTIAL,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    // 4. Restore clean baseline parameters immediately after the effect completes
    if restore_after {
        let restore_time = current_loop_offset + duration_beats;
        schedule_automation(
            target_id,
            PARAM_PITCH,
            crate::evaluator::events_scheduling::AutomationCurve {
                from: 1.0,
                to: 1.0,
                duration_beats: 0.05,
                curve: CURVE_LINEAR,
            },
            restore_time,
            events,
            max_duration,
        );
        schedule_automation(
            target_id,
            PARAM_CUTOFF,
            crate::evaluator::events_scheduling::AutomationCurve {
                from: baseline_cutoff,
                to: baseline_cutoff,
                duration_beats: 0.05,
                curve: CURVE_LINEAR,
            },
            restore_time,
            events,
            max_duration,
        );
        schedule_automation(
            target_id,
            PARAM_GAIN,
            crate::evaluator::events_scheduling::AutomationCurve {
                from: baseline_gain,
                to: baseline_gain,
                duration_beats: 0.05,
                curve: CURVE_LINEAR,
            },
            restore_time,
            events,
            max_duration,
        );
    }
}

/// Schedules vinyl spin-down pitch brake.
pub fn schedule_spin_down(
    target_id: &str,
    duration_beats: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    schedule_tape_stop(
        target_id,
        duration_beats,
        CURVE_EXPONENTIAL,
        current_loop_offset,
        events,
        max_duration,
    );
}

/// Schedules vinyl spin-up acceleration effect.
pub fn schedule_spin_up(
    target_id: &str,
    duration_beats: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    schedule_spin_up_with_baseline(
        target_id,
        duration_beats,
        current_loop_offset,
        (18000.0, 1.0),
        events,
        max_duration,
    );
}

/// Schedules vinyl spin-up acceleration effect to explicit target `(cutoff_hz, gain)`.
pub fn schedule_spin_up_with_baseline(
    target_id: &str,
    duration_beats: f64,
    current_loop_offset: f64,
    baseline: (f64, f64),
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let (baseline_cutoff, baseline_gain) = baseline;
    schedule_automation(
        target_id,
        PARAM_PITCH,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.01,
            to: 1.0,
            duration_beats,
            curve: CURVE_EXPONENTIAL,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    schedule_automation(
        target_id,
        PARAM_CUTOFF,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 60.0,
            to: baseline_cutoff,
            duration_beats,
            curve: CURVE_EXPONENTIAL,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    schedule_automation(
        target_id,
        PARAM_GAIN,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: (baseline_gain * 0.1).min(0.1),
            to: baseline_gain,
            duration_beats,
            curve: CURVE_LINEAR,
        },
        current_loop_offset,
        events,
        max_duration,
    );
}

/// Schedules DJ-style bipolar filter sweeps (-1.0 to 1.0).
/// - Amount < 0: Low-pass filter closing down (neutral 20000Hz -> 80Hz)
/// - Amount > 0: High-pass filter rising up (neutral 20Hz -> 7500Hz)
/// - Amount = 0: Neutral bypass
pub fn schedule_dj_filter(
    target_id: &str,
    amount_from: f64,
    amount_to: f64,
    duration_beats: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let (lpf_from, lpf_to, hpf_from, hpf_to) = (
        dj_amount_to_lpf(amount_from),
        dj_amount_to_lpf(amount_to),
        dj_amount_to_hpf(amount_from),
        dj_amount_to_hpf(amount_to),
    );

    if (lpf_from - lpf_to).abs() > 1.0 {
        schedule_automation(
            target_id,
            PARAM_CUTOFF,
            crate::evaluator::events_scheduling::AutomationCurve {
                from: lpf_from,
                to: lpf_to,
                duration_beats,
                curve: CURVE_EXPONENTIAL,
            },
            current_loop_offset,
            events,
            max_duration,
        );
    }

    if (hpf_from - hpf_to).abs() > 1.0 {
        schedule_automation(
            target_id,
            PARAM_HPF_CUTOFF,
            crate::evaluator::events_scheduling::AutomationCurve {
                from: hpf_from,
                to: hpf_to,
                duration_beats,
                curve: CURVE_EXPONENTIAL,
            },
            current_loop_offset,
            events,
            max_duration,
        );
    }
}

#[inline]
fn dj_amount_to_lpf(amount: f64) -> f64 {
    if amount < 0.0 {
        let norm = (1.0 + amount).clamp(0.0, 1.0);
        80.0 * (250.0_f64).powf(norm)
    } else {
        20000.0
    }
}

#[inline]
fn dj_amount_to_hpf(amount: f64) -> f64 {
    if amount > 0.0 {
        let norm = amount.clamp(0.0, 1.0);
        20.0 * (375.0_f64).powf(norm)
    } else {
        20.0
    }
}

pub fn schedule_wash(
    target_id: &str,
    duration_beats: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    schedule_wash_with_baseline(
        target_id,
        duration_beats,
        current_loop_offset,
        18000.0,
        events,
        max_duration,
    );
}

pub fn schedule_wash_with_baseline(
    target_id: &str,
    duration_beats: f64,
    current_loop_offset: f64,
    baseline_cutoff: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    // 1. HPF/Cutoff rise from 500Hz to 8000Hz (opens filter & cuts low energy as wash swells)
    schedule_automation(
        target_id,
        PARAM_CUTOFF,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 500.0,
            to: 8000.0,
            duration_beats,
            curve: CURVE_EXPONENTIAL,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    // 2. Reverb wet mix swell
    schedule_automation(
        target_id,
        PARAM_MIX,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.15,
            to: 0.85,
            duration_beats,
            curve: CURVE_EXPONENTIAL,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    // 3. Delay feedback swell
    schedule_automation(
        target_id,
        PARAM_FEEDBACK,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.30,
            to: 0.75,
            duration_beats,
            curve: CURVE_LINEAR,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    // 4. Reverb damping reduction for bright ambient shimmer
    schedule_automation(
        target_id,
        PARAM_DAMPING,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.80,
            to: 0.05,
            duration_beats,
            curve: CURVE_LINEAR,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    // 5. Restore clean parameters after wash finishes
    let restore_time = current_loop_offset + duration_beats;
    schedule_automation(
        target_id,
        PARAM_CUTOFF,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: baseline_cutoff,
            to: baseline_cutoff,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );
    schedule_automation(
        target_id,
        PARAM_MIX,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.15,
            to: 0.15,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );
    schedule_automation(
        target_id,
        PARAM_FEEDBACK,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.30,
            to: 0.30,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );
    schedule_automation(
        target_id,
        PARAM_DAMPING,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.80,
            to: 0.80,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );
}

/// Schedules infinite reverb/delay freeze tail hold.
pub fn schedule_freeze(
    target_id: &str,
    duration_beats: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    schedule_automation(
        target_id,
        PARAM_ROOM,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.7,
            to: 1.0,
            duration_beats: 0.25,
            curve: CURVE_LINEAR,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    schedule_automation(
        target_id,
        PARAM_MIX,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.3,
            to: 0.95,
            duration_beats: 0.25,
            curve: CURVE_LINEAR,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    schedule_automation(
        target_id,
        PARAM_FEEDBACK,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.5,
            to: 0.98,
            duration_beats: 0.25,
            curve: CURVE_LINEAR,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    let restore_time = current_loop_offset + duration_beats;
    schedule_automation(
        target_id,
        PARAM_ROOM,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.7,
            to: 0.7,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );
    schedule_automation(
        target_id,
        PARAM_MIX,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.3,
            to: 0.3,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );
    schedule_automation(
        target_id,
        PARAM_FEEDBACK,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 0.5,
            to: 0.5,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );

    *max_duration = max_duration.max(restore_time + 0.05);
}

/// Schedules lo-fi bitcrush and sample rate reduction punch-in.
pub fn schedule_crush(
    target_id: &str,
    bits: f64,
    rate_hz: f64,
    duration_beats: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    schedule_automation(
        target_id,
        PARAM_BITS,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 16.0,
            to: bits.clamp(2.0, 16.0),
            duration_beats: 0.1,
            curve: CURVE_LINEAR,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    schedule_automation(
        target_id,
        PARAM_DOWNSAMPLE,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 1.0,
            to: (44100.0 / rate_hz.max(1000.0)).clamp(1.0, 32.0),
            duration_beats: 0.1,
            curve: CURVE_LINEAR,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    let restore_time = current_loop_offset + duration_beats;
    schedule_automation(
        target_id,
        PARAM_BITS,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 16.0,
            to: 16.0,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );
    schedule_automation(
        target_id,
        PARAM_DOWNSAMPLE,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 1.0,
            to: 1.0,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );

    *max_duration = max_duration.max(restore_time + 0.05);
}

/// Schedules rhythmic gating / tremolo / pumping chopping effect.
pub fn schedule_gate(
    target_id: &str,
    rate_division: f64,
    depth: f64,
    duration_beats: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let step_dur = parse_musical_division(rate_division);
    if step_dur <= 0.0 || duration_beats <= 0.0 {
        return;
    }

    let cycles = (duration_beats / step_dur).round().max(1.0) as usize;
    let min_gain = (1.0 - depth.clamp(0.0, 1.0)).max(0.0);

    for i in 0..cycles {
        let cycle_start = current_loop_offset + (i as f64) * step_dur;
        let half_step = step_dur * 0.5;

        // Pulse high
        schedule_automation(
            target_id,
            PARAM_GAIN,
            crate::evaluator::events_scheduling::AutomationCurve {
                from: min_gain,
                to: 1.0,
                duration_beats: half_step * 0.2,
                curve: CURVE_LINEAR,
            },
            cycle_start,
            events,
            max_duration,
        );

        // Pulse low
        schedule_automation(
            target_id,
            PARAM_GAIN,
            crate::evaluator::events_scheduling::AutomationCurve {
                from: 1.0,
                to: min_gain,
                duration_beats: half_step * SHORT_GATE,
                curve: CURVE_LINEAR,
            },
            cycle_start + half_step,
            events,
            max_duration,
        );
    }

    let restore_time = current_loop_offset + duration_beats;
    schedule_automation(
        target_id,
        PARAM_GAIN,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 1.0,
            to: 1.0,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );
    *max_duration = max_duration.max(restore_time + 0.05);
}

/// Schedules DJ scratch rhythmic modulation bursts.
pub fn schedule_scratch(
    target_id: &str,
    style: &str,
    duration_beats: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let slices = match style {
        "fast" | "chirp" => 8,
        "flare" | "transform" => 6,
        _ => 4,
    };

    let slice_dur = duration_beats / (slices as f64);
    for i in 0..slices {
        let t = current_loop_offset + (i as f64) * slice_dur;
        let (f_start, f_end) = if i % 2 == 0 { (0.5, 2.0) } else { (1.8, 0.3) };

        schedule_automation(
            target_id,
            PARAM_PITCH,
            crate::evaluator::events_scheduling::AutomationCurve {
                from: f_start,
                to: f_end,
                duration_beats: slice_dur,
                curve: CURVE_LINEAR,
            },
            t,
            events,
            max_duration,
        );
    }

    let restore_time = current_loop_offset + duration_beats;
    schedule_automation(
        target_id,
        PARAM_PITCH,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 1.0,
            to: 1.0,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );
    *max_duration = max_duration.max(restore_time + 0.05);
}

/// Schedules an 808 sub-bass pitch drop dive.
pub fn schedule_sub_drop(
    target_id: &str,
    start_midi: f64,
    duration_beats: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let start_hz = crate::theory::midi_to_freq(start_midi);
    let end_hz = 32.7; // Sub C1

    crate::evaluator::events_scheduling::schedule_note_on(
        target_id,
        current_loop_offset,
        crate::evaluator::events_scheduling::NoteSpec {
            note: start_midi,
            duration_beats,
            velocity: 1.0,
        },
        None,
        events,
        max_duration,
    );

    let pitch_ratio_end = (end_hz / start_hz).clamp(0.01, 1.0);
    schedule_automation(
        target_id,
        PARAM_PITCH,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 1.0,
            to: pitch_ratio_end,
            duration_beats,
            curve: CURVE_EXPONENTIAL,
        },
        current_loop_offset,
        events,
        max_duration,
    );

    let restore_time = current_loop_offset + duration_beats;
    schedule_automation(
        target_id,
        PARAM_PITCH,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: 1.0,
            to: 1.0,
            duration_beats: 0.05,
            curve: CURVE_LINEAR,
        },
        restore_time,
        events,
        max_duration,
    );
    *max_duration = max_duration.max(restore_time + 0.05);
}
