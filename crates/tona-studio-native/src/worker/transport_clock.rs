//! Sample-accurate incremental transport beat integrator and loop-window resolver
//! for the native real-time studio worker.

use super::audio_sync::{NativeScheduledSequence, SECONDS_PER_MINUTE};

/// Minimum active loop length in beats (`1/16` note = `0.25` beats), allowing 1-bar loops in
/// `3/4` and `6/8` (`3.0` beats) as well as sub-bar stutter/edit loops to wrap accurately.
pub(super) const MIN_NATIVE_LOOP_SPAN_BEATS: f64 = 0.25;

/// Floating-point epsilon for comparing loop boundaries and dispatch windows.
pub(super) const LOOP_BOUND_EPSILON_BEATS: f64 = 1e-6;

/// Resolved event-dispatch window(s) and playhead position for one incremental clock tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PlayheadStepOutcome {
    /// Updated playhead beat after incremental integration and optional loop-end wrap.
    pub(super) current_beat: f64,
    /// Primary half-open/inclusive dispatch span `(from, to)` when advancing forward.
    pub(super) primary_window: Option<(f64, f64)>,
    /// Secondary post-wrap dispatch span `(loop_start - eps, current_beat)` when loop wrapped.
    pub(super) wrapped_window: Option<(f64, f64)>,
}

/// Resolves the active `(loop_start, loop_end)` window in beats when `loop_enabled` is `true`.
#[must_use]
pub(super) fn resolve_active_loop_bounds(
    loop_region: (f64, f64),
    loop_enabled: bool,
    fallback_loop_length_beats: f64,
) -> Option<(f64, f64)> {
    if !loop_enabled {
        return None;
    }
    let (raw_start, raw_end) = loop_region;
    if raw_end.is_finite()
        && raw_start.is_finite()
        && raw_end > raw_start + LOOP_BOUND_EPSILON_BEATS
    {
        let start = raw_start.max(0.0);
        let span = (raw_end - start).max(MIN_NATIVE_LOOP_SPAN_BEATS);
        return Some((start, start + span));
    }
    if fallback_loop_length_beats.is_finite()
        && fallback_loop_length_beats > LOOP_BOUND_EPSILON_BEATS
    {
        let span = fallback_loop_length_beats.max(MIN_NATIVE_LOOP_SPAN_BEATS);
        return Some((0.0, span));
    }
    None
}

/// Integrates `(delta_samples / sample_rate) * (bpm / 60.0)` incrementally from
/// `seq.accumulated_beat`, preserving continuity across live BPM changes, honoring
/// `loop_enabled == false`, preserving pre-loop intro play-in (`0 <= beat < loop_start`),
/// and wrapping strictly when `raw_beat >= loop_end`.
pub(super) fn step_incremental_playhead(
    seq: &mut NativeScheduledSequence,
    playhead_sample: u64,
    sample_rate: u32,
    bpm: f64,
    loop_region: (f64, f64),
    loop_enabled: bool,
) -> PlayheadStepOutcome {
    let delta_samples = match seq.last_playhead_sample {
        Some(prev) if playhead_sample >= prev => playhead_sample - prev,
        Some(_reset_prev) => playhead_sample,
        None => playhead_sample,
    };
    seq.last_playhead_sample = Some(playhead_sample);

    let delta_beats = if sample_rate > 0 && bpm.is_finite() && bpm > 0.0 {
        (delta_samples as f64 / f64::from(sample_rate)) * (bpm / SECONDS_PER_MINUTE)
    } else {
        0.0
    };

    let raw_beat = (seq.accumulated_beat + delta_beats).max(0.0);
    let prev_dispatched = seq.last_dispatched_beat;

    let outcome = if let Some((s_beat, e_beat)) =
        resolve_active_loop_bounds(loop_region, loop_enabled, seq.loop_length_beats)
        && raw_beat >= e_beat
    {
        let span = (e_beat - s_beat).max(MIN_NATIVE_LOOP_SPAN_BEATS);
        let wrapped = s_beat + (raw_beat - s_beat).rem_euclid(span);
        let primary = (e_beat >= prev_dispatched).then_some((prev_dispatched, e_beat));
        let post_wrap = Some((s_beat - LOOP_BOUND_EPSILON_BEATS, wrapped));
        PlayheadStepOutcome {
            current_beat: wrapped,
            primary_window: primary,
            wrapped_window: post_wrap,
        }
    } else {
        let primary = (raw_beat >= prev_dispatched).then_some((prev_dispatched, raw_beat));
        PlayheadStepOutcome {
            current_beat: raw_beat,
            primary_window: primary,
            wrapped_window: None,
        }
    };

    seq.accumulated_beat = outcome.current_beat;
    seq.last_dispatched_beat = outcome.current_beat;
    outcome
}

/// Anchors incremental playback integration at `beat` and hardware sample counter `sample_pos`.
pub(super) const fn anchor_sequence_clock(
    seq: &mut NativeScheduledSequence,
    beat: f64,
    sample_pos: u64,
    last_dispatched_beat: f64,
) {
    let clamped_beat = if beat.is_finite() { beat.max(0.0) } else { 0.0 };
    seq.accumulated_beat = clamped_beat;
    seq.last_playhead_sample = Some(sample_pos);
    seq.last_dispatched_beat = last_dispatched_beat;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use audio_engine::{RealtimeAudioConfig, RealtimeAudioDriver};
    use parking_lot::RwLock;
    use tona_studio_core::StudioCore;
    use tona_studio_protocol::{
        command::TransportCommand,
        ids::{Beat, ClientSeq},
    };

    use super::*;
    use crate::{
        persistence::WorkerPersistence,
        worker::{
            audio_prefs::apply_preferences_update,
            audio_sync::{NativeScheduledSequence, SCHEDULED_SEQUENCE},
            calibration_tone::CalibrationTestToneControl,
            handle_transport,
        },
    };

    #[test]
    fn incremental_beat_integration_stays_continuous_across_live_bpm_scrub() {
        let mut seq = NativeScheduledSequence {
            loop_length_beats: 512.0,
            ..NativeScheduledSequence::default()
        };
        let sr = 48_000_u32;
        anchor_sequence_clock(&mut seq, 0.0, 0, -LOOP_BOUND_EPSILON_BEATS);

        // Play 60s at 120 BPM (= 120.0 beats; naive formula at 130 BPM would jump +10.0 beats to 130.0!)
        let samples_60s = u64::from(sr) * 60;
        let at_120 =
            step_incremental_playhead(&mut seq, samples_60s, sr, 120.0, (0.0, 512.0), false);
        assert!((at_120.current_beat - 120.0).abs() < 1e-9);

        // Scrub BPM from 120 -> 130 and advance one 480-sample block (10 ms = 130/6000 beats)
        let delta_samples = 480_u64;
        let expected_delta = (delta_samples as f64 / f64::from(sr)) * (130.0 / 60.0);
        let after_scrub = step_incremental_playhead(
            &mut seq,
            samples_60s + delta_samples,
            sr,
            130.0,
            (0.0, 512.0),
            false,
        );
        assert!(
            (after_scrub.current_beat - (120.0 + expected_delta)).abs() < 1e-9,
            "BPM scrub 120->130 must advance smoothly by {expected_delta} beats, got {}",
            after_scrub.current_beat
        );
        let (win_from, win_to) = after_scrub
            .primary_window
            .expect("must emit single narrow dispatch window");
        assert!((win_from - 120.0).abs() < 1e-9);
        assert!((win_to - win_from - expected_delta).abs() < 1e-9);
        assert!(after_scrub.wrapped_window.is_none());
    }

    #[test]
    fn respects_loop_disabled_pre_loop_intro_play_in_and_three_quarter_bar_loop() {
        let sr = 48_000_u32;

        // 1. loop_enabled == false: never wraps past loop_end (16.0) or seq.loop_length_beats (16.0)
        let mut unlooped = NativeScheduledSequence {
            loop_length_beats: 16.0,
            ..NativeScheduledSequence::default()
        };
        anchor_sequence_clock(&mut unlooped, 14.0, 0, 14.0);
        // Advance 3s @ 120 BPM = +6.0 beats -> lands at 20.0 (unwrapped)
        let linear = step_incremental_playhead(
            &mut unlooped,
            u64::from(sr) * 3,
            sr,
            120.0,
            (0.0, 16.0),
            false,
        );
        assert!((linear.current_beat - 20.0).abs() < 1e-9);
        assert!(linear.wrapped_window.is_none());

        // 2. Pre-loop intro play-in with loop 5..9 (16..32): starting at 0.0 plays 0..16 smoothly, wraps only at >= 32
        let mut intro_seq = NativeScheduledSequence {
            loop_length_beats: 32.0,
            ..NativeScheduledSequence::default()
        };
        anchor_sequence_clock(&mut intro_seq, 0.0, 0, -LOOP_BOUND_EPSILON_BEATS);
        let in_intro = step_incremental_playhead(
            &mut intro_seq,
            u64::from(sr) * 6,
            sr,
            120.0,
            (16.0, 32.0),
            true,
        );
        assert!((in_intro.current_beat - 12.0).abs() < 1e-9);
        assert!(in_intro.wrapped_window.is_none());

        // Advance +10.75s (+21.5 beats): 12.0 + 21.5 = 33.5 >= 32.0 -> wraps to 17.5
        let after_end = step_incremental_playhead(
            &mut intro_seq,
            u64::from(sr) * 16 + 36_000,
            sr,
            120.0,
            (16.0, 32.0),
            true,
        );
        assert!((after_end.current_beat - 17.5).abs() < 1e-9);
        assert_eq!(after_end.primary_window, Some((12.0, 32.0)));
        assert_eq!(
            after_end.wrapped_window,
            Some((16.0 - LOOP_BOUND_EPSILON_BEATS, 17.5))
        );

        // 3. 1-bar loop in 3/4 / 6/8 (3.0 beats < old 4.0 floor) wraps accurately at 3.0 beats
        let mut waltz = NativeScheduledSequence {
            loop_length_beats: 3.0,
            ..NativeScheduledSequence::default()
        };
        anchor_sequence_clock(&mut waltz, 0.0, 0, -LOOP_BOUND_EPSILON_BEATS);
        // 1.75s @ 120 BPM = 3.5 beats -> wraps mod 3.0 to 0.5 beats (NOT staying at 3.5!)
        let wrapped_waltz = step_incremental_playhead(
            &mut waltz,
            u64::from(sr) + 36_000,
            sr,
            120.0,
            (0.0, 3.0),
            true,
        );
        assert!((wrapped_waltz.current_beat - 0.5).abs() < 1e-9);
        assert!(wrapped_waltz.wrapped_window.is_some());
    }

    #[test]
    fn stop_and_seek_reanchor_native_transport_and_warp_metronome_volume_updates() {
        let mut persistence = WorkerPersistence::new();
        let mut core = StudioCore::new();
        let mut driver = RealtimeAudioDriver::new_headless(RealtimeAudioConfig::default());
        let cal = Arc::new(CalibrationTestToneControl::new());
        let cb = Arc::new(RwLock::new(None));

        let mut live_state =
            crate::worker::live_audition_and_stop::NativeLiveAuditionAndMeters::default();

        handle_transport(
            &mut core,
            &mut persistence,
            &mut live_state,
            (
                ClientSeq(1),
                &TransportCommand::Seek {
                    position: Beat(12.5),
                },
            ),
            &cb,
            &driver,
            &cal,
        );
        assert!((core.state().transport.playhead.0 - 12.5).abs() < 1e-9);
        SCHEDULED_SEQUENCE.with(|cell| {
            let seq = cell.borrow();
            assert!((seq.accumulated_beat - 12.5).abs() < 1e-9);
            assert!(seq.last_playhead_sample.is_some());
        });

        handle_transport(
            &mut core,
            &mut persistence,
            &mut live_state,
            (ClientSeq(2), &TransportCommand::Stop),
            &cb,
            &driver,
            &cal,
        );
        assert!(!core.state().transport.is_playing);
        assert!(core.state().transport.playhead.0.abs() < 1e-9);
        SCHEDULED_SEQUENCE.with(|cell| {
            let seq = cell.borrow();
            assert!(seq.accumulated_beat.abs() < 1e-9);
            assert!(seq.last_playhead_sample.is_some());
        });

        // Preferences nested under `"warp"` must update `metronome_volume_db`
        apply_preferences_update(
            &mut core,
            None,
            r#"{"warp":{"metronomeVolumeDb":-14.5,"metronomeEnabled":true}}"#,
            &mut driver,
            &cal,
        );
        assert!(core.state().transport.metronome_enabled);
        assert!((core.state().transport.metronome_volume_db - (-14.5)).abs() < 1e-4);
    }
}
