//! Instant 1-Liner Preset Filters and Tone Shapers for `Tona`.
//!
//! Chainable sound-design macros for synths, drums, samples, and audio nodes:
//! - `.telephone()`: migrated to the embedded standard library (`stdlib/`) (SPEC §0.7) — no longer a Rust arm.
//! - `.underwater()` / `.preset_filter(#underwater)`: Deep 380Hz lowpass + resonance warmth.
//! - `.radio()` / `.preset_filter(#radio)`: Bandpass 600Hz - 4000Hz + tape saturation.
//! - `.acid_squelch()` / `.preset_filter(#acid_squelch)`: Resonant 1200Hz peak with 0.92 resonance.
//! - `.sub_boost()` / `.preset_filter(#sub_boost)`: 60Hz low shelf boost + 25Hz subsonic filter.
//! - `.air()` / `.preset_filter(#air)`: 11.5kHz high-shelf silky shimmer.
//! - `.dub()` / `.preset_filter(#dub)`: Tape delay 3/16 + 0.65 feedback + spring reverb.
//! - `.lofi()` / `.crush()`: 8-bit reduction + 8kHz downsampling.
//! - `.drive(amount)` / `.overdrive(amount)`: Warm analog saturation.
//! - `.dj(amount)` / `.dj_filter(amount)`: Bipolar DJ filter sweep.

use alloc::vec::Vec;

use crate::{
    evaluator::{
        constants::{
            CURVE_EXPONENTIAL, CURVE_LINEAR, PARAM_BITS, PARAM_CUTOFF, PARAM_DOWNSAMPLE,
            PARAM_DRIVE, PARAM_ENV_MOD, PARAM_FEEDBACK, PARAM_GAIN, PARAM_HPF_CUTOFF, PARAM_MIX,
            PARAM_RESONANCE,
        },
        events_scheduling::schedule_automation,
    },
    types::ScheduledEvent,
};

#[inline]
fn set_static(
    target_id: &str,
    param: &str,
    val: f64,
    duration_beats: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    schedule_automation(
        target_id,
        param,
        crate::evaluator::events_scheduling::AutomationCurve {
            from: val,
            to: val,
            duration_beats,
            curve: CURVE_LINEAR,
        },
        current_loop_offset,
        events,
        max_duration,
    );
}

/// Applies an instant preset filter or tone shaper to the target audio node.
pub fn apply_preset_filter(
    target_id: &str,
    preset_name: &str,
    events: &mut Vec<ScheduledEvent>,
    current_loop_offset: f64,
    duration_beats: f64,
    max_duration: &mut f64,
) {
    let lower = preset_name.trim_start_matches('#').to_ascii_lowercase();

    match lower.as_str() {
        "underwater" | "submerged" => {
            // Deep lowpass 360Hz + 0.75 resonance
            set_static(
                target_id,
                PARAM_CUTOFF,
                360.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_RESONANCE,
                0.75,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_ENV_MOD,
                0.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "radio" | "transistor" | "am_radio" => {
            // Narrow bandpass 650Hz - 4200Hz + saturation
            set_static(
                target_id,
                PARAM_HPF_CUTOFF,
                650.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_CUTOFF,
                4200.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_DRIVE,
                0.40,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "acid_squelch" | "squelch" | "303" => {
            // Squelchy resonance (0.92) + envelope sweep
            set_static(
                target_id,
                PARAM_RESONANCE,
                0.92,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            schedule_automation(
                target_id,
                PARAM_CUTOFF,
                crate::evaluator::events_scheduling::AutomationCurve {
                    from: 400.0,
                    to: 2800.0,
                    duration_beats,
                    curve: CURVE_EXPONENTIAL,
                },
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "sub_boost" | "sub_punch" | "bass_boost" => {
            // 60Hz punch boost + subsonic cut
            set_static(
                target_id,
                PARAM_HPF_CUTOFF,
                28.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_CUTOFF,
                220.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_GAIN,
                1.35,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "air" | "shimmer" | "presence" => {
            // High frequency presence boost
            set_static(
                target_id,
                PARAM_HPF_CUTOFF,
                80.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_CUTOFF,
                18000.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "dub" | "space_echo" => {
            // Tape delay 3/16 + spring reverb
            set_static(
                target_id,
                PARAM_FEEDBACK,
                0.68,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_MIX,
                0.55,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "lofi" | "crush" | "bitcrush" => {
            // 8-bit reduction + 8kHz downsampling
            set_static(
                target_id,
                PARAM_BITS,
                8.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_DOWNSAMPLE,
                5.5,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "vinyl" | "vinyl_sim" | "record" | "cassette" | "tape" | "type4" | "gritty_12bit"
        | "12bit" | "drive" | "overdrive" | "warmth" | "saturation" | "jazz_warmth" | "jazz"
        | "mellow" | "tine_piano" | "reed_piano" | "epiano" => apply_preset_filter_extended(
            target_id,
            &lower,
            events,
            current_loop_offset,
            duration_beats,
            max_duration,
        ),
        _ => {
            // Generic filter fallback
            set_static(
                target_id,
                PARAM_CUTOFF,
                1500.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
    }
}

/// Extended preset filters: vinyl/tape/sampler emulation, drive, jazz presets.
fn apply_preset_filter_extended(
    target_id: &str,
    preset_name: &str,
    events: &mut Vec<ScheduledEvent>,
    current_loop_offset: f64,
    duration_beats: f64,
    max_duration: &mut f64,
) {
    match preset_name {
        "vinyl" | "vinyl_sim" | "record" => {
            set_static(
                target_id,
                PARAM_CUTOFF,
                7500.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_DRIVE,
                0.22,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "cassette" | "tape" | "type4" => {
            set_static(
                target_id,
                PARAM_CUTOFF,
                5500.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_DRIVE,
                0.30,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "gritty_12bit" | "12bit" => {
            set_static(
                target_id,
                PARAM_BITS,
                12.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_DOWNSAMPLE,
                1.7,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "drive" | "overdrive" | "warmth" | "saturation" => {
            set_static(
                target_id,
                "drive",
                0.45,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "jazz_warmth" | "jazz" | "mellow" => {
            set_static(
                target_id,
                PARAM_CUTOFF,
                3800.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_DRIVE,
                0.15,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        "tine_piano" | "reed_piano" | "epiano" => {
            set_static(
                target_id,
                PARAM_CUTOFF,
                4200.0,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
            set_static(
                target_id,
                PARAM_RESONANCE,
                0.35,
                duration_beats,
                current_loop_offset,
                events,
                max_duration,
            );
        }
        _ => {}
    }
}
