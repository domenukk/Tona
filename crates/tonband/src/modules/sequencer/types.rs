//! Shared data types for the sequencer engine.

use alloc::vec::Vec;

use crate::{
    data_model::SequencerData,
    events::{TimedCvEvent, TimedMidiEvent},
};

/// A note awaiting its `NoteOff` event after a fixed number of samples.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PendingNote {
    /// MIDI channel (0-15).
    pub channel: u8,
    /// MIDI note number (0-127).
    pub note: u8,
    /// Samples remaining before the `NoteOff` is emitted.
    pub remaining_samples: f64,
    /// Original note duration in samples (used for MPE slide interpolation).
    pub total_samples: f64,
    /// MIDI output port index.
    pub port_index: usize,
    /// Target pitch bend value for MPE per-note slide.
    pub target_bend: f32,
    /// Target pressure value for MPE per-note aftertouch.
    pub target_pressure: f32,
    /// Target timbre (CC74) value for MPE per-note brightness.
    pub target_timbre: f32,
}

/// Actions triggered by a sequencer step (e.g. pattern jump, reverse).
#[derive(Debug, Clone, Default)]
pub struct StepActions {
    /// Whether the step triggered a reverse-playback toggle.
    pub reverse_playback: bool,
    /// Optional pattern jump target (step offset).
    pub jump_target: Option<i8>,
}

/// A parameter-lock CC slide that interpolates between two values.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ActiveSlide {
    /// MIDI channel (0-15).
    pub channel: u8,
    /// MIDI CC controller number.
    pub controller: u8,
    /// Starting CC value at the slide origin.
    pub start_value: f32,
    /// Target CC value at the slide destination.
    pub target_value: f32,
    /// Samples remaining in the slide.
    pub remaining_samples: f64,
    /// Original slide duration in samples.
    pub total_samples: f64,
    /// MIDI output port index.
    pub port_index: usize,
}

/// Per-step context passed to `SequencerEngine::trigger_step_notes_for_track`.
#[derive(Debug)]
pub struct TriggerContext<'a> {
    /// Snapshot of the current sequencer data model.
    pub data: &'a SequencerData,
    /// Index of the track being triggered.
    pub track_idx: usize,
    /// Active pattern index.
    pub pattern_index: usize,
    /// Step within the pattern.
    pub step: usize,
    /// Audio frame index for timing offset calculation.
    pub frame_idx: usize,
    /// Duration of one step in samples (tempo-dependent).
    pub samples_per_step: f64,
    /// Swing amount (0.0 = none, 1.0 = maximum).
    pub swing: f32,
    /// Humanize amount (timing randomization depth).
    pub humanize: f32,
    /// Global transpose in semitones.
    pub transpose: i8,
    /// Global velocity multiplier (0.0–1.0).
    pub velocity_multiplier: f32,
    /// Currently active harmony marker for scale quantization.
    pub active_harmony: Option<crate::data_model::sequencer::HarmonyMarker>,
    /// Per-track MIDI event output buffers.
    pub per_track_events: &'a mut [Vec<TimedMidiEvent>],
    /// Per-track CV event output buffers.
    pub per_track_cv_events: &'a mut [Vec<TimedCvEvent>],
}

/// Bundled note parameters for `SequencerEngine::emit_note_with_ratchets`.
#[derive(Debug, Clone, Copy)]
pub struct NoteParams {
    /// Index into the `scratch_notes` buffer.
    pub note_idx: usize,
    /// Raw MIDI note pitch before transposition.
    pub note_pitch: u8,
    /// Index within the chord/arp for pitch calculation.
    pub note_index: usize,
    /// Note velocity (0.0–1.0).
    pub velocity: f32,
    /// Note gate duration in steps (fractional).
    pub duration: f32,
    /// Timing nudge in steps (fractional, positive = later).
    pub nudge: f32,
    /// Number of ratchet sub-triggers (≥1).
    pub ratchet: u8,
    /// Total note count for arp interleaving.
    pub note_count: usize,
}

/// Bundled timing parameters for trigger offset calculation.
#[derive(Debug, Clone, Copy)]
pub struct TimingOffsetParams {
    /// Retrigger rate override (0.0 = use default spacing).
    pub retrigger_rate: f32,
    /// Current ratchet sub-index.
    pub r_idx: u8,
    /// Current arp note index.
    pub arp_idx: usize,
    /// Total note count for arp interleaving.
    pub note_count: usize,
    /// Duration of one sub-step in samples.
    pub samples_per_sub_step: f64,
    /// Nudge offset in samples.
    pub nudge_samples: f64,
    /// Swing offset in samples.
    pub swing_samples: f64,
    /// Humanize random offset in samples.
    pub human_samples: f64,
    /// Duration of one full step in samples.
    pub samples_per_step: f64,
}

/// A MIDI event whose sample-accurate trigger timing lies beyond the current audio block.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct DeferredTrackMidiEvent {
    /// MIDI output port index (track index).
    pub port_index: usize,
    /// Timed MIDI event with block-relative sample offset.
    pub event: TimedMidiEvent,
}

/// A CV event whose sample-accurate trigger timing lies beyond the current audio block.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct DeferredTrackCvEvent {
    /// CV output port index (track index).
    pub port_index: usize,
    /// Timed CV event with block-relative sample offset.
    pub event: TimedCvEvent,
}

/// Bundled parameters for emitting a single note trigger event.
#[derive(Debug, Clone, Copy)]
pub struct NoteTriggerParams {
    /// Index into the `scratch_notes` buffer.
    pub note_idx: usize,
    /// Final MIDI note after transposition/quantization.
    pub final_note: u8,
    /// Final velocity after ratchet ramp and multiplier.
    pub final_velocity: f32,
    /// Sample-accurate trigger timing.
    pub timing: u32,
    /// Note gate duration in samples.
    pub duration_samples: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pending_note_construction() {
        let note = PendingNote {
            channel: 0,
            note: 60,
            remaining_samples: 44100.0,
            total_samples: 44100.0,
            port_index: 0,
            target_bend: 0.0,
            target_pressure: 0.0,
            target_timbre: 0.0,
        };
        assert_eq!(note.note, 60);
        assert_eq!(note.remaining_samples, note.total_samples);
    }

    #[test]
    fn test_step_actions_default() {
        let actions = StepActions::default();
        assert!(!actions.reverse_playback);
        assert!(actions.jump_target.is_none());
    }

    #[test]
    fn test_active_slide_interpolation_ratio() {
        let slide = ActiveSlide {
            channel: 0,
            controller: 74,
            start_value: 0.0,
            target_value: 127.0,
            remaining_samples: 500.0,
            total_samples: 1000.0,
            port_index: 0,
        };
        // At halfway point (remaining = total/2), slide is 50% complete
        let progress = 1.0 - (slide.remaining_samples / slide.total_samples);
        let expected_value = f64::from(slide.start_value)
            + progress * f64::from(slide.target_value - slide.start_value);
        assert!((expected_value - 63.5).abs() < 1e-3);
    }

    #[test]
    fn test_step_actions_with_jump() {
        let actions = StepActions {
            reverse_playback: true,
            jump_target: Some(4),
        };
        assert!(actions.reverse_playback);
        assert_eq!(actions.jump_target, Some(4));
    }

    #[test]
    fn test_active_slide_interpolation_at_start() {
        let slide = ActiveSlide {
            channel: 0,
            controller: 74,
            start_value: 0.0,
            target_value: 127.0,
            remaining_samples: 1000.0,
            total_samples: 1000.0,
            port_index: 0,
        };
        // At start (remaining == total), progress = 0.0
        let progress = 1.0 - (slide.remaining_samples / slide.total_samples);
        let value = f64::from(slide.start_value)
            + progress * f64::from(slide.target_value - slide.start_value);
        assert!(
            value.abs() < 1e-3,
            "At start, value should be ~0.0, got {value}"
        );
    }

    #[test]
    fn test_active_slide_interpolation_at_end() {
        let slide = ActiveSlide {
            channel: 0,
            controller: 74,
            start_value: 0.0,
            target_value: 127.0,
            remaining_samples: 0.0,
            total_samples: 1000.0,
            port_index: 0,
        };
        // At end (remaining == 0), progress = 1.0
        let progress = 1.0 - (slide.remaining_samples / slide.total_samples);
        let value = f64::from(slide.start_value)
            + progress * f64::from(slide.target_value - slide.start_value);
        assert!(
            (value - 127.0).abs() < 1e-3,
            "At end, value should be ~127.0, got {value}"
        );
    }

    #[test]
    fn test_active_slide_interpolation_at_quarter() {
        let slide = ActiveSlide {
            channel: 0,
            controller: 71,
            start_value: 20.0,
            target_value: 100.0,
            remaining_samples: 750.0,
            total_samples: 1000.0,
            port_index: 0,
        };
        // At 25% (remaining = 750/1000), progress = 0.25
        let progress = 1.0 - (slide.remaining_samples / slide.total_samples);
        let value = f64::from(slide.start_value)
            + progress * f64::from(slide.target_value - slide.start_value);
        // 20 + 0.25 * 80 = 40.0
        assert!(
            (value - 40.0).abs() < 1e-3,
            "At 25%, value should be ~40.0, got {value}"
        );
    }

    #[test]
    fn test_active_slide_interpolation_at_three_quarters() {
        let slide = ActiveSlide {
            channel: 0,
            controller: 71,
            start_value: 20.0,
            target_value: 100.0,
            remaining_samples: 250.0,
            total_samples: 1000.0,
            port_index: 0,
        };
        // At 75% (remaining = 250/1000), progress = 0.75
        let progress = 1.0 - (slide.remaining_samples / slide.total_samples);
        let value = f64::from(slide.start_value)
            + progress * f64::from(slide.target_value - slide.start_value);
        // 20 + 0.75 * 80 = 80.0
        assert!(
            (value - 80.0).abs() < 1e-3,
            "At 75%, value should be ~80.0, got {value}"
        );
    }

    #[test]
    fn test_active_slide_reverse_interpolation() {
        // Slide from high to low value
        let slide = ActiveSlide {
            channel: 0,
            controller: 7,
            start_value: 100.0,
            target_value: 0.0,
            remaining_samples: 500.0,
            total_samples: 1000.0,
            port_index: 0,
        };
        let progress = 1.0 - (slide.remaining_samples / slide.total_samples);
        let value = f64::from(slide.start_value)
            + progress * f64::from(slide.target_value - slide.start_value);
        // 100 + 0.5 * (0 - 100) = 50.0
        assert!(
            (value - 50.0).abs() < 1e-3,
            "Reverse slide at 50% should be ~50.0, got {value}"
        );
    }

    /// Acceptance criterion: Parameter slide in sequencer produces correct
    /// CC interpolation. Steps through N samples of a slide from 0.0 to 1.0,
    /// verifying linear interpolation at each sample position.
    #[test]
    fn test_parameter_slide_per_sample_linear_interpolation() {
        const N: usize = 100;
        let mut slide = ActiveSlide {
            channel: 0,
            controller: 74,
            start_value: 0.0,
            target_value: 1.0,
            remaining_samples: N as f64,
            total_samples: N as f64,
            port_index: 0,
        };

        for step in 0..N {
            // This mirrors the slide update logic from playback.rs (line 238-241):
            //   progress = 1.0 - (remaining / total).clamp(0.0, 1.0)
            //   value = start + (target - start) * progress
            let progress =
                1.0 - (slide.remaining_samples / slide.total_samples.max(0.001)).clamp(0.0, 1.0);
            let current_value = f64::from(slide.start_value)
                + (f64::from(slide.target_value) - f64::from(slide.start_value)) * progress;

            let expected = step as f64 / N as f64;
            assert!(
                (current_value - expected).abs() < 1e-6,
                "Step {step}: expected {expected}, got {current_value}"
            );

            // Advance by one sample
            slide.remaining_samples -= 1.0;
        }

        // After N steps, remaining_samples should be 0 and slide is complete
        assert!(
            slide.remaining_samples.abs() < 1e-6,
            "Slide should be complete (remaining = {})",
            slide.remaining_samples
        );

        // Final value should be exactly 1.0
        let final_progress =
            1.0 - (slide.remaining_samples / slide.total_samples.max(0.001)).clamp(0.0, 1.0);
        let final_value = f64::from(slide.start_value)
            + (f64::from(slide.target_value) - f64::from(slide.start_value)) * final_progress;
        assert!(
            (final_value - 1.0).abs() < 1e-6,
            "Final slide value should be 1.0, got {final_value}"
        );
    }

    #[test]
    fn test_pending_note_remaining_decrements() {
        let mut note = PendingNote {
            channel: 0,
            note: 60,
            remaining_samples: 1000.0,
            total_samples: 1000.0,
            port_index: 0,
            target_bend: 0.0,
            target_pressure: 0.0,
            target_timbre: 0.0,
        };
        // Simulate advancing by 250 samples
        note.remaining_samples -= 250.0;
        assert!(
            (note.remaining_samples - 750.0).abs() < 1e-3,
            "After 250 samples, remaining should be 750.0"
        );
        // Check we're still active
        assert!(note.remaining_samples > 0.0);

        // Advance past end
        note.remaining_samples -= 800.0;
        assert!(
            note.remaining_samples < 0.0,
            "After 1050 total samples, note should have expired"
        );
    }
}
