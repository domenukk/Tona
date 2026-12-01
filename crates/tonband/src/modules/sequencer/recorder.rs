use alloc::vec::Vec;

use crate::{
    data_model::{NoteEvent, QuantizeGrid, SequencerData},
    events::{MidiEvent, TimedMidiEvent},
    fast_math::{
        FastMathExt, Q32_ONE_I64, Q32_SHIFT, f32_to_i64_q32_32_soft_free, f64_eq_soft_free,
        f64_to_i64_q32_32_soft_free, i64_q32_32_to_f64_soft_free, q32_mul_i64, q32_round_int,
    },
};

const SIXTEENTH_BEAT_Q32: i64 = Q32_ONE_I64 / 4;
const CLOSE_SIXTEENTH_EPS_Q32: i64 = 4_294_967; // ~0.001 beats in Q31.32
const BEATS_PER_STEP_F32: f32 = 0.25;
const MILLI_SCALE_U64: u64 = 1_000;

#[inline]
#[must_use]
const fn quantize_grid_beats_q32(grid: QuantizeGrid) -> i64 {
    match grid {
        QuantizeGrid::Grid1_4 => Q32_ONE_I64,
        QuantizeGrid::Grid1_8 => Q32_ONE_I64 / 2,
        QuantizeGrid::Grid1_8T => Q32_ONE_I64 / 3,
        QuantizeGrid::Grid1_16 => Q32_ONE_I64 / 4,
        QuantizeGrid::Grid1_16T => Q32_ONE_I64 / 6,
        QuantizeGrid::Grid1_32 => Q32_ONE_I64 / 8,
        QuantizeGrid::Grid1_64 => Q32_ONE_I64 / 16,
    }
}

/// `RecordingNote` struct.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RecordingNote {
    /// The `channel`.
    pub channel: u8,
    /// The `note`.
    pub note: u8,
    /// The `start_step`.
    pub start_step: f32,
    /// The `track_index`.
    pub track_index: usize,
    /// The `velocity`.
    pub velocity: f32,
}

/// `RecordingMode` enum.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, Default)]
pub enum RecordingMode {
    #[default]
    Pattern,
    Timeline(f64), // Absolute beat position
}

impl PartialEq for RecordingMode {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        match (*self, *other) {
            (Self::Pattern, Self::Pattern) => true,
            (Self::Timeline(a), Self::Timeline(b)) => f64_eq_soft_free(a, b),
            _ => false,
        }
    }
}

/// `RecordingContext` struct.
#[derive(Debug, Clone)]
pub struct RecordingContext {
    /// The `current_step_f`.
    pub current_step_f: f32,
    /// The `active_track_index`.
    pub active_track_index: usize,
    /// The `current_pattern_index`.
    pub current_pattern_index: usize,
    /// The `default_steps`.
    pub default_steps: usize,
}

/// Handles real-time MIDI recording into the sequencer.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SequencerRecorder {
    /// Notes currently being recorded.
    pub recording_notes: Vec<RecordingNote>,
    /// Whether recording is enabled.
    pub recording_enabled: bool,
    /// Quantization enabled.
    pub quantize: bool,
    /// Quantization grid.
    #[serde(default)]
    pub quantize_grid: QuantizeGrid,
}

impl SequencerRecorder {
    /// `new()` function.
    #[must_use]
    pub fn new() -> Self {
        let cap = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
            16
        } else {
            64
        };
        Self {
            recording_notes: Vec::with_capacity(cap),
            recording_enabled: false,
            quantize: false,
            quantize_grid: QuantizeGrid::default(),
        }
    }

    /// `handle_event` function.
    pub fn handle_event(
        &mut self,
        timed_event: &TimedMidiEvent,
        data: &mut SequencerData,
        mode: RecordingMode,
        ctx: &RecordingContext,
    ) {
        if !self.recording_enabled && mode == RecordingMode::Pattern {
            return;
        }

        match timed_event.event {
            MidiEvent::NoteOn { note, velocity, .. } if velocity > 0.0 => {
                self.recording_notes.push(RecordingNote {
                    channel: 0,
                    note,
                    start_step: ctx.current_step_f,
                    track_index: ctx.active_track_index,
                    velocity,
                });
            }
            MidiEvent::NoteOff { note, .. }
            | MidiEvent::NoteOn {
                note,
                velocity: 0.0,
                ..
            } => {
                let note_match = |rn: &RecordingNote| {
                    rn.note == note && rn.track_index == ctx.active_track_index
                };
                if let Some(idx) = self.recording_notes.iter().rposition(note_match) {
                    let rn = self.recording_notes.remove(idx);
                    let duration = (ctx.current_step_f - rn.start_step).max(0.1_f32);

                    Self::add_note_to_data(
                        &rn,
                        duration,
                        data,
                        mode,
                        self.quantize,
                        self.quantize_grid,
                        ctx,
                    );
                }
            }
            _ => {
                crate::logging::debug!(
                    "Unhandled MIDI event in SequencerRecorder::handle_event: {event:?}",
                    event = timed_event.event
                );
            }
        }
    }

    fn add_note_to_data(
        rn: &RecordingNote,
        duration: f32,
        data: &mut SequencerData,
        mode: RecordingMode,
        quantize: bool,
        quantize_grid: QuantizeGrid,
        ctx: &RecordingContext,
    ) {
        if rn.track_index >= data.tracks.len() {
            return;
        }

        match mode {
            RecordingMode::Pattern => {
                Self::add_note_pattern(rn, duration, data, quantize, quantize_grid, ctx);
            }
            RecordingMode::Timeline(abs_beat) => {
                Self::add_note_timeline(rn, duration, data, quantize, quantize_grid, ctx, abs_beat);
            }
        }
    }

    /// Records a note into the current pattern with optional swing-aware quantization.
    fn add_note_pattern(
        rn: &RecordingNote,
        duration: f32,
        data: &mut SequencerData,
        quantize: bool,
        quantize_grid: QuantizeGrid,
        ctx: &RecordingContext,
    ) {
        let pattern_len = data.tracks[rn.track_index]
            .patterns
            .get(ctx.current_pattern_index)
            .map_or(ctx.default_steps, |p| p.length);

        let mut step_in_pattern = crate::dsp::rem_euclid_f32(rn.start_step, pattern_len as f32)
            .clamp(0.0, pattern_len as f32);

        if quantize {
            let grid_size = quantize_grid.to_step_size();
            let combined_groove = Self::compute_combined_groove(data, rn.track_index, ctx);

            step_in_pattern = Self::quantize_step_f32(
                step_in_pattern,
                grid_size,
                combined_groove,
                data.quantize_strength,
            );
        }

        if ctx.current_pattern_index < data.tracks[rn.track_index].patterns.len() {
            data.tracks[rn.track_index].patterns[ctx.current_pattern_index].add_note(NoteEvent {
                step: step_in_pattern,
                note: rn.note,
                note_index: 0,
                velocity: rn.velocity,
                duration,
                ..Default::default()
            });

            #[cfg(feature = "std")]
            crate::logging::info!(
                "Sequencer Rec Finished (Pattern): note {} step {} dur {}",
                rn.note,
                step_in_pattern,
                duration
            );
        }
    }

    /// Records a note onto the timeline comp lane with optional swing-aware quantization.
    fn add_note_timeline(
        rn: &RecordingNote,
        duration: f32,
        data: &mut SequencerData,
        quantize: bool,
        quantize_grid: QuantizeGrid,
        ctx: &RecordingContext,
        abs_beat: f64,
    ) {
        // Ensure comp lane exists
        if data.tracks[rn.track_index].comping.lanes.is_empty() {
            data.tracks[rn.track_index]
                .comping
                .lanes
                .push(crate::data_model::CompLane {
                    name: "Takes".into(),
                    regions: Vec::new(),
                });
        }

        let abs_beat_q32 = f64_to_i64_q32_32_soft_free(abs_beat);
        let beat_whole = abs_beat_q32 >> Q32_SHIFT;
        let beat_milli = ((u64::from(abs_beat_q32 as u32) * MILLI_SCALE_U64) >> Q32_SHIFT) as u32;
        let take_id = if beat_milli == 0 {
            alloc::format!("take_{}_{beat_whole}", rn.note)
        } else {
            alloc::format!("take_{}_{beat_whole}.{beat_milli:03}", rn.note)
        };
        let mut start_offset_q32 = f32_to_i64_q32_32_soft_free(rn.start_step * BEATS_PER_STEP_F32);
        let length_beats_q32 = f32_to_i64_q32_32_soft_free(duration * BEATS_PER_STEP_F32);

        if quantize {
            let grid_size_beats_q32 = quantize_grid_beats_q32(quantize_grid);
            let combined_groove = Self::compute_combined_groove(data, rn.track_index, ctx);
            let abs_start_q32 = abs_beat_q32.saturating_add(start_offset_q32);

            let quantized_q32 = Self::quantize_step_q32(
                abs_start_q32,
                grid_size_beats_q32,
                combined_groove,
                data.quantize_strength,
            );
            start_offset_q32 =
                start_offset_q32.saturating_add(quantized_q32.saturating_sub(abs_start_q32));
        }

        let start_beat_f64 =
            i64_q32_32_to_f64_soft_free(abs_beat_q32.saturating_add(start_offset_q32));
        let length_beats_f64 = i64_q32_32_to_f64_soft_free(length_beats_q32);
        let media_offset_f64 = i64_q32_32_to_f64_soft_free(start_offset_q32);

        let lane = &mut data.tracks[rn.track_index].comping.lanes[0];
        lane.regions.push(crate::data_model::TakeRegion {
            id: take_id.into(),
            start_beat: start_beat_f64,
            length_beats: length_beats_f64,
            media_offset_beats: media_offset_f64,
            notes: alloc::vec![crate::data_model::NoteEvent {
                step: 0.0,
                note: rn.note,
                note_index: 0,
                velocity: rn.velocity,
                duration,
                ..crate::data_model::NoteEvent::default()
            }],
        });

        #[cfg(feature = "std")]
        crate::logging::info!(
            "Sequencer Rec Finished (Timeline): note {} abs_beat {} dur (beats) {}",
            rn.note,
            start_beat_f64,
            length_beats_f64
        );
    }

    /// Computes combined groove from pattern swing, track swing, and global groove.
    fn compute_combined_groove(
        data: &SequencerData,
        track_index: usize,
        ctx: &RecordingContext,
    ) -> f32 {
        let pattern = data.tracks[track_index]
            .patterns
            .get(ctx.current_pattern_index);
        let pattern_swing = pattern.map_or(0.0, |p| p.swing);
        let track_level_swing = data.tracks.get(track_index).and_then(|t| t.swing);
        (track_level_swing.unwrap_or(pattern_swing) + data.groove_amount).clamp(0.0, 1.0)
    }

    /// Quantizes a step position to the nearest swing-aware grid point (f32 version).
    fn quantize_step_f32(
        step: f32,
        grid_size: f32,
        combined_groove: f32,
        quantize_strength: f32,
    ) -> f32 {
        use crate::constants::SWING_FACTOR;

        let mut closest = step;
        let mut min_dist = f32::MAX;
        let base_grid = (step / grid_size).fast_floor() * grid_size;

        for i in -1..=2 {
            let straight = base_grid + i as f32 * grid_size;
            let mut swung = straight;

            let is_odd_16th = (straight.fast_round() as i32 % 2) != 0;
            let is_integer = (straight - straight.fast_round()).abs() < 0.001;
            if is_odd_16th && is_integer {
                swung += combined_groove * SWING_FACTOR as f32;
            }

            let dist = (step - swung).abs();
            if dist < min_dist {
                min_dist = dist;
                closest = straight;
            }
        }

        step + (closest - step) * quantize_strength
    }

    /// Quantizes an absolute beat position in Q31.32 to the nearest swing-aware grid point (`0` soft-float).
    fn quantize_step_q32(
        abs_start_q32: i64,
        grid_size_beats_q32: i64,
        combined_groove: f32,
        quantize_strength: f32,
    ) -> i64 {
        use crate::constants::SWING_FACTOR;

        if grid_size_beats_q32 <= 0 {
            return abs_start_q32;
        }

        let mut closest_q32 = abs_start_q32;
        let mut min_dist = u64::MAX;
        let base_grid_q32 = abs_start_q32
            .div_euclid(grid_size_beats_q32)
            .saturating_mul(grid_size_beats_q32);
        let swing_shift_q32 = f32_to_i64_q32_32_soft_free(
            combined_groove * (SWING_FACTOR as f32) * BEATS_PER_STEP_F32,
        );

        for i in -1_i64..=2_i64 {
            let straight_q32 = base_grid_q32.saturating_add(i.saturating_mul(grid_size_beats_q32));
            let mut swung_q32 = straight_q32;

            let sixteenth_index = q32_round_int(straight_q32.saturating_mul(4));
            let is_odd_16th = (sixteenth_index & 1) != 0;
            let nearest_16th_q32 = sixteenth_index.saturating_mul(SIXTEENTH_BEAT_Q32);
            let is_close =
                straight_q32.abs_diff(nearest_16th_q32) < (CLOSE_SIXTEENTH_EPS_Q32 as u64);

            if is_odd_16th && is_close {
                swung_q32 = swung_q32.saturating_add(swing_shift_q32);
            }

            let dist = abs_start_q32.abs_diff(swung_q32);
            if dist < min_dist {
                min_dist = dist;
                closest_q32 = straight_q32;
            }
        }

        let strength_q32 = f32_to_i64_q32_32_soft_free(quantize_strength);
        abs_start_q32.saturating_add(q32_mul_i64(
            closest_q32.saturating_sub(abs_start_q32),
            strength_q32,
        ))
    }

    /// `reset(&mut` function.
    pub fn reset(&mut self) {
        self.recording_notes.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_recorder_default_state() {
        let recorder = SequencerRecorder::new();
        assert!(!recorder.recording_enabled);
        assert!(!recorder.quantize);
        assert_eq!(recorder.recording_notes.len(), 0);
    }

    #[test]
    fn test_recorder_reset() {
        let mut recorder = SequencerRecorder::new();
        recorder.recording_notes.push(RecordingNote {
            channel: 0,
            note: 60,
            start_step: 0.0,
            track_index: 0,
            velocity: 0.8,
        });
        assert_eq!(recorder.recording_notes.len(), 1);
        recorder.reset();
        assert_eq!(recorder.recording_notes.len(), 0);
    }

    #[test]
    fn test_recording_mode_default() {
        let mode = RecordingMode::default();
        assert_eq!(mode, RecordingMode::Pattern);
    }

    #[test]
    fn test_recording_mode_timeline() {
        let mode = RecordingMode::Timeline(4.0);
        assert!(matches!(mode, RecordingMode::Timeline(b) if (b - 4.0).abs() < 1e-10));
    }

    #[test]
    fn test_recording_context_fields() {
        let ctx = RecordingContext {
            current_step_f: 3.5,
            active_track_index: 2,
            current_pattern_index: 0,
            default_steps: 16,
        };
        assert_eq!(ctx.active_track_index, 2);
        assert_eq!(ctx.default_steps, 16);
    }

    #[test]
    fn test_record_note_on_off_adds_to_pattern() {
        let mut recorder = SequencerRecorder::new();
        recorder.recording_enabled = true;
        let mut data = SequencerData::default();

        let ctx = RecordingContext {
            current_step_f: 0.0,
            active_track_index: 0,
            current_pattern_index: 0,
            default_steps: 32,
        };

        // Send NoteOn at step 0
        let note_on = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                note: 60,
                velocity: 0.8,
                channel: 0,
            },
        };
        recorder.handle_event(&note_on, &mut data, RecordingMode::Pattern, &ctx);

        // Note should be in recording_notes
        assert_eq!(recorder.recording_notes.len(), 1);
        assert_eq!(recorder.recording_notes[0].note, 60);

        // Send NoteOff at step 4
        let ctx_off = RecordingContext {
            current_step_f: 4.0,
            ..ctx
        };
        let note_off = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                note: 60,
                velocity: 0.0,
                channel: 0,
            },
        };
        recorder.handle_event(&note_off, &mut data, RecordingMode::Pattern, &ctx_off);

        // Recording note should be removed
        assert_eq!(recorder.recording_notes.len(), 0);

        // Note should be added to the pattern
        let notes = &data.tracks[0].patterns[0].notes;
        assert_eq!(notes.len(), 1, "Should have recorded 1 note");
        assert_eq!(notes[0].note, 60);
        assert!((notes[0].velocity - 0.8).abs() < 0.01);
        assert!(
            (notes[0].duration - 4.0).abs() < 0.01,
            "Duration should be 4 steps"
        );
        assert!(notes[0].step.abs() < 0.01, "Note should start at step 0");
    }

    #[test]
    fn test_record_disabled_produces_no_notes() {
        let mut recorder = SequencerRecorder::new();
        recorder.recording_enabled = false;
        let mut data = SequencerData::default();

        let ctx = RecordingContext {
            current_step_f: 0.0,
            active_track_index: 0,
            current_pattern_index: 0,
            default_steps: 32,
        };

        let note_on = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                note: 60,
                velocity: 0.8,
                channel: 0,
            },
        };
        recorder.handle_event(&note_on, &mut data, RecordingMode::Pattern, &ctx);

        // Should not record when disabled
        assert_eq!(recorder.recording_notes.len(), 0);
        assert_eq!(data.tracks[0].patterns[0].notes.len(), 0);
    }

    #[test]
    fn test_record_minimum_duration_enforced() {
        let mut recorder = SequencerRecorder::new();
        recorder.recording_enabled = true;
        let mut data = SequencerData::default();

        let ctx = RecordingContext {
            current_step_f: 5.0,
            active_track_index: 0,
            current_pattern_index: 0,
            default_steps: 32,
        };

        // NoteOn at step 5
        let note_on = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                note: 64,
                velocity: 0.9,
                channel: 0,
            },
        };
        recorder.handle_event(&note_on, &mut data, RecordingMode::Pattern, &ctx);

        // Immediate NoteOff at the same step (duration = 0, should be clamped to 0.1)
        let note_off = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                note: 64,
                velocity: 0.0,
                channel: 0,
            },
        };
        recorder.handle_event(&note_off, &mut data, RecordingMode::Pattern, &ctx);

        let notes = &data.tracks[0].patterns[0].notes;
        assert_eq!(notes.len(), 1);
        assert!(
            notes[0].duration >= 0.1,
            "Duration should be at least 0.1, got {}",
            notes[0].duration
        );
    }

    #[test]
    fn test_record_multiple_notes_simultaneously() {
        let mut recorder = SequencerRecorder::new();
        recorder.recording_enabled = true;
        let mut data = SequencerData::default();

        let ctx = RecordingContext {
            current_step_f: 0.0,
            active_track_index: 0,
            current_pattern_index: 0,
            default_steps: 32,
        };

        // NoteOn for C and E simultaneously
        for note in [60, 64] {
            let note_on = TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    note,
                    velocity: 0.7,
                    channel: 0,
                },
            };
            recorder.handle_event(&note_on, &mut data, RecordingMode::Pattern, &ctx);
        }
        assert_eq!(recorder.recording_notes.len(), 2);

        // NoteOff at step 2
        let ctx_off = RecordingContext {
            current_step_f: 2.0,
            ..ctx
        };
        for note in [60, 64] {
            let note_off = TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    note,
                    velocity: 0.0,
                    channel: 0,
                },
            };
            recorder.handle_event(&note_off, &mut data, RecordingMode::Pattern, &ctx_off);
        }

        assert_eq!(recorder.recording_notes.len(), 0);
        assert_eq!(
            data.tracks[0].patterns[0].notes.len(),
            2,
            "Should record both notes"
        );
    }

    #[test]
    fn test_record_note_wraps_around_pattern() {
        let mut recorder = SequencerRecorder::new();
        recorder.recording_enabled = true;
        let mut data = SequencerData::default();
        data.tracks[0].patterns[0].length = 16;

        let ctx = RecordingContext {
            current_step_f: 20.0, // Step 20 in a 16-step pattern → wraps to step 4
            active_track_index: 0,
            current_pattern_index: 0,
            default_steps: 16,
        };

        let note_on = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                note: 72,
                velocity: 0.6,
                channel: 0,
            },
        };
        recorder.handle_event(&note_on, &mut data, RecordingMode::Pattern, &ctx);

        let ctx_off = RecordingContext {
            current_step_f: 22.0,
            ..ctx
        };
        let note_off = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                note: 72,
                velocity: 0.0,
                channel: 0,
            },
        };
        recorder.handle_event(&note_off, &mut data, RecordingMode::Pattern, &ctx_off);

        let notes = &data.tracks[0].patterns[0].notes;
        assert_eq!(notes.len(), 1);
        // Step 20 % 16 = 4
        assert!(
            (notes[0].step - 4.0).abs() < 0.01,
            "Step should wrap to 4, got {}",
            notes[0].step
        );
    }
}
