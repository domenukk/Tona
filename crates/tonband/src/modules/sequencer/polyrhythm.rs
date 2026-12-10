//! Polyrhythmic sequencer extensions.
//!
//! Provides independent time signatures per track, polymeter support
//! (different bar lengths), phase-locked restart points for resynchronisation,
//! per-track swing, and beat-grid calculations for UI display.

use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

use crate::fast_math::{
    Q32_ONE_I64, Q32_SHIFT, Q64_SHIFT, f32_to_f64_soft_free, f64_to_i64_q32_32_soft_free,
    i64_q32_32_to_f64_soft_free, i128_q64_to_f64_soft_free, ieee754::fast_absf,
};

const PHASE_LOCK_TOLERANCE_Q32: i64 = 42_949_673; // ~0.01 beats in Q31.32
const SWING_DEADBAND_F32: f32 = 0.001;
const QUARTER_NOTES_PER_WHOLE: u64 = 4;
const BEAT_GRID_SAFETY_LIMIT: usize = 10_000;

// --- Time Signature ---

/// A time signature expressed as numerator/denominator (e.g. 3/4, 7/8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeSignature {
    /// Beats per bar (numerator).
    pub numerator: u8,
    /// Beat unit (denominator, typically 4 or 8).
    pub denominator: u8,
}

impl Default for TimeSignature {
    fn default() -> Self {
        Self {
            numerator: 4,
            denominator: 4,
        }
    }
}

impl TimeSignature {
    /// Create a new time signature.
    #[must_use]
    pub fn new(numerator: u8, denominator: u8) -> Self {
        Self {
            numerator: numerator.max(1),
            denominator: denominator.max(1),
        }
    }

    /// Returns the bar length as a fraction of a whole note.
    /// E.g. 4/4 = 1.0 whole note, 3/4 = 0.75, 6/8 = 0.75, 7/8 = 0.875.
    #[must_use]
    pub fn bar_length_whole_notes(&self) -> f64 {
        let den = i128::from(self.denominator.max(1));
        let q64 = (i128::from(self.numerator) << Q64_SHIFT) / den;
        i128_q64_to_f64_soft_free(q64)
    }

    /// Returns the number of steps in one bar, given a step resolution
    /// (steps per quarter note, e.g. 4 for 16th notes).
    #[must_use]
    pub fn steps_per_bar(&self, steps_per_quarter: u32) -> u32 {
        // Bar length in quarter notes = numerator * (4 / denominator).
        let den = u64::from(self.denominator.max(1));
        ((u64::from(self.numerator) * QUARTER_NOTES_PER_WHOLE * u64::from(steps_per_quarter)) / den)
            as u32
    }
}

// --- PolyrhythmTrack ---

/// Per-track polyrhythm configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolyrhythmTrack {
    /// This track's time signature.
    pub time_signature: TimeSignature,
    /// Per-track swing amount (-1.0 to 1.0, 0 = straight).
    pub swing: f32,
    /// Whether this track is in polymeter mode.
    /// When true, the track uses its own bar length instead of the global one.
    pub polymeter: bool,
    /// Phase offset in beats for this track (allows shifting the groove).
    pub phase_offset: f64,
}

impl Default for PolyrhythmTrack {
    fn default() -> Self {
        Self {
            time_signature: TimeSignature::default(),
            swing: 0.0,
            polymeter: false,
            phase_offset: 0.0,
        }
    }
}

impl PolyrhythmTrack {
    /// Create a new polyrhythm track with the given time signature.
    #[must_use]
    pub fn new(time_signature: TimeSignature) -> Self {
        Self {
            time_signature,
            ..Self::default()
        }
    }

    /// Compute the step position for this track at a given global beat position.
    ///
    /// `global_beat` is the absolute beat position from the transport.
    /// `steps_per_quarter` is the step resolution (e.g. 4 for 16th notes).
    ///
    /// Returns `(bar_index, step_within_bar)`.
    #[must_use]
    pub fn step_at_beat(&self, global_beat: f64, steps_per_quarter: u32) -> (u64, u32) {
        let beat_q32 = f64_to_i64_q32_32_soft_free(global_beat)
            .saturating_add(f64_to_i64_q32_32_soft_free(self.phase_offset))
            .max(0);

        let steps_per_bar = self.time_signature.steps_per_bar(steps_per_quarter);
        if steps_per_bar == 0 {
            return (0, 0);
        }

        // Convert beat position to step position.
        // One quarter note = `steps_per_quarter` steps.
        let total_steps = ((beat_q32 as u128 * u128::from(steps_per_quarter)) >> Q32_SHIFT) as u64;
        let bar_index = total_steps / u64::from(steps_per_bar);
        let step_in_bar = (total_steps % u64::from(steps_per_bar)) as u32;
        (bar_index, step_in_bar)
    }

    /// Apply swing to a step timing.
    ///
    /// `step_index` is the absolute step index.
    /// Returns a fractional offset in steps to add to the step timing.
    #[must_use]
    pub fn swing_offset(&self, step_index: u64) -> f64 {
        if fast_absf(self.swing) < SWING_DEADBAND_F32 {
            return 0.0;
        }
        // Apply swing to every other step (odd steps are delayed).
        if step_index % 2 == 1 {
            f32_to_f64_soft_free(self.swing * 0.5)
        } else {
            0.0
        }
    }
}

// --- PolyrhythmState ---

/// Manages polyrhythmic state for multiple tracks.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PolyrhythmState {
    /// Per-track polyrhythm configuration.
    pub tracks: Vec<PolyrhythmTrack>,
    /// Global steps per quarter note (resolution).
    pub steps_per_quarter: u32,
    /// Whether phase-locked restart is enabled.
    pub phase_lock_enabled: bool,
    /// Beat interval for phase-locked restart (e.g. every 4 beats).
    pub phase_lock_interval_beats: f64,
}

impl PolyrhythmState {
    /// Create a new polyrhythm state for the given number of tracks.
    #[must_use]
    pub fn new(num_tracks: usize) -> Self {
        let tracks = (0..num_tracks)
            .map(|_| PolyrhythmTrack::default())
            .collect();
        Self {
            tracks,
            steps_per_quarter: 4, // 16th-note resolution
            phase_lock_enabled: false,
            phase_lock_interval_beats: 4.0,
        }
    }

    /// Set the time signature for a specific track.
    pub fn set_track_time_signature(&mut self, track_idx: usize, time_sig: TimeSignature) {
        if let Some(track) = self.tracks.get_mut(track_idx) {
            track.time_signature = time_sig;
        }
    }

    /// Enable or disable polymeter mode for a specific track.
    pub fn set_track_polymeter(&mut self, track_idx: usize, enabled: bool) {
        if let Some(track) = self.tracks.get_mut(track_idx) {
            track.polymeter = enabled;
        }
    }

    /// Set per-track swing.
    pub fn set_track_swing(&mut self, track_idx: usize, swing: f32) {
        if let Some(track) = self.tracks.get_mut(track_idx) {
            track.swing = swing.clamp(-1.0, 1.0);
        }
    }

    /// Check if a phase-locked restart should happen at the given beat position.
    #[must_use]
    pub const fn should_restart(&self, global_beat: f64) -> bool {
        let interval_q32 = f64_to_i64_q32_32_soft_free(self.phase_lock_interval_beats);
        if !self.phase_lock_enabled || interval_q32 <= 0 {
            return false;
        }
        let beat_q32 = f64_to_i64_q32_32_soft_free(global_beat);
        let remainder = beat_q32.rem_euclid(interval_q32);
        remainder < PHASE_LOCK_TOLERANCE_Q32
            || remainder > (interval_q32 - PHASE_LOCK_TOLERANCE_Q32)
    }

    /// Compute the step position for each track at a given global beat position.
    ///
    /// Returns a Vec of (`bar_index`, `step_within_bar`) tuples.
    #[must_use]
    pub fn all_track_steps(&self, global_beat: f64) -> Vec<(u64, u32)> {
        self.tracks
            .iter()
            .map(|track| track.step_at_beat(global_beat, self.steps_per_quarter))
            .collect()
    }

    /// Calculate a beat grid suitable for UI display.
    ///
    /// Returns the positions (in beats) of all beat boundaries within the
    /// given range `[start_beat, end_beat)` for each track.
    #[must_use]
    pub fn beat_grid(&self, start_beat: f64, end_beat: f64) -> Vec<Vec<f64>> {
        let mut grids = Vec::with_capacity(self.tracks.len());
        let start_q32 = f64_to_i64_q32_32_soft_free(start_beat);
        let end_q32 = f64_to_i64_q32_32_soft_free(end_beat);

        for track in &self.tracks {
            let mut grid = Vec::new();
            let den = i64::from(track.time_signature.denominator);
            if den <= 0 {
                grids.push(grid);
                continue;
            }
            let beat_interval_q32 = (4_i64 * Q32_ONE_I64) / den;
            if beat_interval_q32 <= 0 {
                grids.push(grid);
                continue;
            }

            let offset_q32 = f64_to_i64_q32_32_soft_free(track.phase_offset);
            let rel_start = start_q32.saturating_sub(offset_q32);
            let first_beat_idx = rel_start
                .saturating_add(beat_interval_q32 - 1)
                .div_euclid(beat_interval_q32);
            let mut beat_idx = first_beat_idx;

            loop {
                let pos_q32 = beat_idx
                    .saturating_mul(beat_interval_q32)
                    .saturating_add(offset_q32);
                if pos_q32 >= end_q32 {
                    break;
                }
                if pos_q32 >= start_q32 {
                    grid.push(i64_q32_32_to_f64_soft_free(pos_q32));
                }
                beat_idx += 1;

                if grid.len() > BEAT_GRID_SAFETY_LIMIT {
                    break;
                }
            }

            grids.push(grid);
        }

        grids
    }

    /// Compute the Least Common Multiple of all track bar lengths (in steps).
    /// This is useful for determining when all tracks re-align (the polyrhythmic cycle).
    #[must_use]
    pub fn cycle_length_steps(&self) -> u64 {
        if self.tracks.is_empty() {
            return 0;
        }
        let mut lcm_val: u64 = 1;
        for track in &self.tracks {
            let bar_steps = u64::from(track.time_signature.steps_per_bar(self.steps_per_quarter));
            if bar_steps > 0 {
                lcm_val = lcm(lcm_val, bar_steps);
            }
        }
        lcm_val
    }
}

/// Greatest common divisor (Euclidean algorithm).
#[must_use]
const fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a
}

/// Least common multiple.
#[must_use]
const fn lcm(a: u64, b: u64) -> u64 {
    if a == 0 || b == 0 {
        return 0;
    }
    (a / gcd(a, b)).saturating_mul(b)
}

// --- Tests ---

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_time_signature_default() {
        let ts = TimeSignature::default();
        assert_eq!(ts.numerator, 4);
        assert_eq!(ts.denominator, 4);
    }

    #[test]
    fn test_time_signature_bar_length() {
        let ts_4_4 = TimeSignature::new(4, 4);
        assert!((ts_4_4.bar_length_whole_notes() - 1.0).abs() < 1e-10);

        let ts_3_4 = TimeSignature::new(3, 4);
        assert!((ts_3_4.bar_length_whole_notes() - 0.75).abs() < 1e-10);

        let ts_6_8 = TimeSignature::new(6, 8);
        assert!((ts_6_8.bar_length_whole_notes() - 0.75).abs() < 1e-10);

        let ts_7_8 = TimeSignature::new(7, 8);
        assert!((ts_7_8.bar_length_whole_notes() - 0.875).abs() < 1e-10);
    }

    #[test]
    fn test_time_signature_steps_per_bar() {
        let ts_4_4 = TimeSignature::new(4, 4);
        // 4/4 at 4 steps per quarter = 16 steps.
        assert_eq!(ts_4_4.steps_per_bar(4), 16);

        let ts_3_4 = TimeSignature::new(3, 4);
        // 3/4 at 4 steps per quarter = 12 steps.
        assert_eq!(ts_3_4.steps_per_bar(4), 12);

        let ts_6_8 = TimeSignature::new(6, 8);
        // 6/8 at 4 steps per quarter: each 8th = 2 steps, 6 eighths = 12 steps.
        assert_eq!(ts_6_8.steps_per_bar(4), 12);

        let ts_5_4 = TimeSignature::new(5, 4);
        assert_eq!(ts_5_4.steps_per_bar(4), 20);
    }

    #[test]
    fn test_polyrhythm_track_step_at_beat() {
        let track = PolyrhythmTrack::new(TimeSignature::new(4, 4));
        // At beat 0, step 0 in bar 0.
        let (bar, step) = track.step_at_beat(0.0, 4);
        assert_eq!(bar, 0);
        assert_eq!(step, 0);

        // At beat 4.0 (one bar of 4/4), should be bar 1, step 0.
        let (bar, step) = track.step_at_beat(4.0, 4);
        assert_eq!(bar, 1);
        assert_eq!(step, 0);

        // At beat 1.0, should be bar 0, step 4.
        let (bar, step) = track.step_at_beat(1.0, 4);
        assert_eq!(bar, 0);
        assert_eq!(step, 4);
    }

    #[test]
    fn test_polyrhythm_track_3_4_vs_4_4() {
        let track_3_4 = PolyrhythmTrack::new(TimeSignature::new(3, 4));
        let track_4_4 = PolyrhythmTrack::new(TimeSignature::new(4, 4));

        // After 3 beats, 3/4 completes bar 0 while 4/4 is at step 12 of bar 0.
        let (bar_3, step_3) = track_3_4.step_at_beat(3.0, 4);
        let (bar_4, step_4) = track_4_4.step_at_beat(3.0, 4);

        assert_eq!(bar_3, 1, "3/4 should be in bar 1 at beat 3");
        assert_eq!(step_3, 0, "3/4 should be at step 0 of bar 1 at beat 3");
        assert_eq!(bar_4, 0, "4/4 should still be in bar 0 at beat 3");
        assert_eq!(step_4, 12, "4/4 should be at step 12 at beat 3");
    }

    #[test]
    fn test_polyrhythm_swing_offset() {
        let mut track = PolyrhythmTrack {
            swing: 0.5,
            ..Default::default()
        };

        // Even steps should have no swing.
        assert!((track.swing_offset(0) - 0.0).abs() < 1e-10);
        assert!((track.swing_offset(2) - 0.0).abs() < 1e-10);

        // Odd steps should be delayed.
        assert!((track.swing_offset(1) - 0.25).abs() < 1e-10);
        assert!((track.swing_offset(3) - 0.25).abs() < 1e-10);

        // No swing.
        track.swing = 0.0;
        assert!((track.swing_offset(1) - 0.0).abs() < 1e-10);
    }

    #[test]
    fn test_polyrhythm_state_new() {
        let state = PolyrhythmState::new(4);
        assert_eq!(state.tracks.len(), 4);
        assert_eq!(state.steps_per_quarter, 4);
    }

    #[test]
    fn test_polyrhythm_state_set_track_params() {
        let mut state = PolyrhythmState::new(2);
        state.set_track_time_signature(0, TimeSignature::new(3, 4));
        state.set_track_polymeter(0, true);
        state.set_track_swing(1, 0.6);

        assert_eq!(state.tracks[0].time_signature, TimeSignature::new(3, 4));
        assert!(state.tracks[0].polymeter);
        assert!((state.tracks[1].swing - 0.6).abs() < 1e-5);
    }

    #[test]
    fn test_polyrhythm_state_phase_lock_restart() {
        let mut state = PolyrhythmState::new(2);
        state.phase_lock_enabled = true;
        state.phase_lock_interval_beats = 4.0;

        assert!(state.should_restart(0.0));
        assert!(state.should_restart(4.0));
        assert!(state.should_restart(8.0));
        assert!(!state.should_restart(2.5));
        assert!(!state.should_restart(1.0));
    }

    #[test]
    fn test_polyrhythm_all_track_steps() {
        let mut state = PolyrhythmState::new(2);
        state.set_track_time_signature(0, TimeSignature::new(3, 4));
        state.set_track_time_signature(1, TimeSignature::new(4, 4));

        let steps = state.all_track_steps(6.0);
        assert_eq!(steps.len(), 2);
        // Track 0 (3/4): 6 beats / 3 beats per bar = 2 bars. Bar 2, step 0.
        assert_eq!(steps[0], (2, 0));
        // Track 1 (4/4): 6 beats / 4 beats per bar = 1 bar + 2 beats. Bar 1, step 8.
        assert_eq!(steps[1], (1, 8));
    }

    #[test]
    fn test_polyrhythm_cycle_length() {
        let mut state = PolyrhythmState::new(2);
        state.set_track_time_signature(0, TimeSignature::new(3, 4));
        state.set_track_time_signature(1, TimeSignature::new(4, 4));
        // 3/4 = 12 steps, 4/4 = 16 steps.  LCM(12, 16) = 48.
        assert_eq!(state.cycle_length_steps(), 48);
    }

    #[test]
    fn test_polyrhythm_beat_grid() {
        let mut state = PolyrhythmState::new(1);
        state.set_track_time_signature(0, TimeSignature::new(4, 4));

        let grids = state.beat_grid(0.0, 4.0);
        assert_eq!(grids.len(), 1);
        // 4/4 has beats at 0, 1, 2, 3 in range [0, 4).
        assert_eq!(grids[0].len(), 4);
        for (i, &pos) in grids[0].iter().enumerate() {
            assert!(
                (pos - i as f64).abs() < 1e-10,
                "Beat {i} at wrong position {pos}"
            );
        }
    }

    #[test]
    fn test_gcd_lcm() {
        assert_eq!(gcd(12, 8), 4);
        assert_eq!(gcd(7, 5), 1);
        assert_eq!(gcd(0, 5), 5);
        assert_eq!(lcm(12, 8), 24);
        assert_eq!(lcm(3, 4), 12);
        assert_eq!(lcm(0, 5), 0);
    }

    #[test]
    fn test_polyrhythm_phase_offset() {
        let mut track = PolyrhythmTrack::new(TimeSignature::new(4, 4));
        track.phase_offset = 1.0; // Shift by 1 beat.

        // At beat 0 with offset 1, effective position is beat 1 → step 4.
        let (bar, step) = track.step_at_beat(0.0, 4);
        assert_eq!(bar, 0);
        assert_eq!(step, 4);
    }

    #[test]
    fn test_polyrhythm_swing_clamp() {
        let mut state = PolyrhythmState::new(1);
        state.set_track_swing(0, 5.0);
        assert!(
            (state.tracks[0].swing - 1.0).abs() < 1e-5,
            "Swing should be clamped to 1.0"
        );

        state.set_track_swing(0, -5.0);
        assert!(
            (state.tracks[0].swing + 1.0).abs() < 1e-5,
            "Swing should be clamped to -1.0"
        );
    }

    #[test]
    fn test_polyrhythm_3_4_and_4_4_realign_at_lcm() {
        let mut state = PolyrhythmState::new(2);
        state.set_track_time_signature(0, TimeSignature::new(3, 4));
        state.set_track_time_signature(1, TimeSignature::new(4, 4));

        // LCM cycle = 48 steps. At the end of the cycle (12 beats for both),
        // both tracks should be at bar boundary (step 0).
        let lcm_beats = 12.0; // LCM(3,4) = 12 quarter notes

        let steps = state.all_track_steps(lcm_beats);
        assert_eq!(
            steps[0].1, 0,
            "3/4 track should realign to step 0 at {lcm_beats} beats"
        );
        assert_eq!(
            steps[1].1, 0,
            "4/4 track should realign to step 0 at {lcm_beats} beats"
        );
    }

    #[test]
    fn test_polyrhythm_5_4_step_counting() {
        let track = PolyrhythmTrack::new(TimeSignature::new(5, 4));
        // 5/4 has 20 steps per bar (at 4 steps per quarter)
        assert_eq!(
            track.time_signature.steps_per_bar(4),
            20,
            "5/4 should have 20 steps per bar"
        );

        // At beat 5 (1 bar complete), should be bar 1, step 0
        let (bar, step) = track.step_at_beat(5.0, 4);
        assert_eq!(bar, 1);
        assert_eq!(step, 0);

        // At beat 2.5 (mid-bar), step = 2.5 * 4 = 10
        let (bar, step) = track.step_at_beat(2.5, 4);
        assert_eq!(bar, 0);
        assert_eq!(step, 10);
    }

    #[test]
    fn test_polyrhythm_7_8_time_signature() {
        let ts = TimeSignature::new(7, 8);
        // 7/8 = 7 * (1/8) = 7 * 0.5 quarter notes = 3.5 quarter notes per bar
        let bar_len = ts.bar_length_whole_notes();
        assert!(
            (bar_len - 0.875).abs() < 1e-10,
            "7/8 bar length should be 0.875 whole notes, got {bar_len}"
        );
        // Steps per bar at 4 steps/quarter: 3.5 * 4 = 14
        assert_eq!(ts.steps_per_bar(4), 14);
    }

    #[test]
    fn test_polyrhythm_triple_meter_cycle() {
        let mut state = PolyrhythmState::new(3);
        state.set_track_time_signature(0, TimeSignature::new(3, 4)); // 12 steps
        state.set_track_time_signature(1, TimeSignature::new(4, 4)); // 16 steps
        state.set_track_time_signature(2, TimeSignature::new(5, 4)); // 20 steps

        // LCM(12, 16, 20) = 240
        let cycle = state.cycle_length_steps();
        assert_eq!(
            cycle, 240,
            "LCM(12, 16, 20) should be 240 steps, got {cycle}"
        );
    }

    #[test]
    fn test_polyrhythm_beat_grid_3_4() {
        let mut state = PolyrhythmState::new(1);
        state.set_track_time_signature(0, TimeSignature::new(3, 4));

        let grids = state.beat_grid(0.0, 6.0);
        assert_eq!(grids.len(), 1);
        // 3/4 in 6 beats = 2 bars, beats at: 0, 1, 2, 3, 4, 5
        assert_eq!(grids[0].len(), 6);
    }

    #[test]
    fn test_polyrhythm_polymeter_flag() {
        let mut state = PolyrhythmState::new(2);
        state.set_track_time_signature(0, TimeSignature::new(3, 4));
        state.set_track_polymeter(0, true);

        assert!(state.tracks[0].polymeter);
        assert!(!state.tracks[1].polymeter);
    }

    #[test]
    fn test_polyrhythm_phase_offset_wraps_correctly() {
        let mut track = PolyrhythmTrack::new(TimeSignature::new(4, 4));
        track.phase_offset = 4.0; // Shift by 1 full bar

        // At beat 0 with offset of 4 beats (1 full bar), should wrap to bar 1, step 0
        let (bar, step) = track.step_at_beat(0.0, 4);
        assert_eq!(bar, 1);
        assert_eq!(step, 0);
    }

    #[test]
    fn test_polyrhythm_phase_lock_interval() {
        let mut state = PolyrhythmState::new(1);
        state.phase_lock_enabled = true;
        state.phase_lock_interval_beats = 8.0;

        // Should restart at multiples of 8 beats
        assert!(state.should_restart(0.0));
        assert!(state.should_restart(8.0));
        assert!(state.should_restart(16.0));
        assert!(!state.should_restart(4.0));
        assert!(!state.should_restart(7.9));
    }
}
