use alloc::vec::Vec;

use fast_rands::Rand;

use super::{engine::TriggerContext, node::SequencerNode};
use crate::{
    data_model::sequencer::PATTERNS_PER_TRACK,
    events::{MidiEvent, TimedCvEvent, TimedMidiEvent},
    fast_math::{
        Q32_SHIFT, ext::FastMathExt, f32_to_i64_q32_32_soft_free, i128_q64_to_f64_soft_free,
        q64_div_to_q64,
    },
    graph::{DataBatch, DataValue, ProcessContext},
};

mod ports;
#[cfg(test)]
mod tests;

/// Minimum clamped per-pattern `time_division` multiplier (`1/16x` speed).
pub(crate) const MIN_TIME_DIVISION_MULT: f32 = 0.0625;
/// Maximum clamped per-pattern `time_division` multiplier (`16x` speed).
pub(crate) const MAX_TIME_DIVISION_MULT: f32 = 16.0;
/// Tolerance around `1.0` within which a pattern uses the base unity step grid.
pub(crate) const UNITY_TIME_DIV_EPSILON: f32 = 1e-4;

/// Clamps a raw pattern `time_division` multiplier into a safe positive finite range.
#[inline]
#[must_use]
pub(crate) fn sanitize_time_division(raw: f32) -> f32 {
    if raw.is_finite() && raw > 0.0 {
        raw.clamp(MIN_TIME_DIVISION_MULT, MAX_TIME_DIVISION_MULT)
    } else {
        1.0
    }
}

/// Computes `floor(abs_step * time_division)` using Q31.32 integer math (`0` soft-float calls).
#[inline]
#[must_use]
const fn scaled_abs_step(abs_step: i64, time_division: f32) -> i64 {
    let sanitized = if time_division.is_finite() && time_division > 0.0 {
        time_division
    } else {
        1.0
    };
    let div_q32 = f32_to_i64_q32_32_soft_free(sanitized);
    (((abs_step as i128).saturating_mul(div_q32 as i128)) >> Q32_SHIFT) as i64
}

impl SequencerNode {
    #[inline(never)]
    pub(crate) fn handle_inputs(
        &mut self,
        inputs: &DataBatch,
        context: &ProcessContext<'_>,
        per_track_events: &mut [Vec<TimedMidiEvent>],
        per_track_cv_events: &mut [Vec<TimedCvEvent>],
    ) {
        let bpm = context.transport.bpm;

        // Process Input MIDI Buffer
        if let Some(DataValue::Midi(input_events)) = inputs.first() {
            for timed_event in input_events.as_ref() {
                self.process_incoming_midi(
                    timed_event,
                    per_track_events,
                    per_track_cv_events,
                    inputs,
                    context,
                    bpm,
                );
            }
        }

        // Process Pending MIDI in-place to preserve heap capacity on the RT thread
        for idx in 0..self.pending_midi.len() {
            let timed_event = self.pending_midi[idx];
            self.process_incoming_midi(
                &timed_event,
                per_track_events,
                per_track_cv_events,
                inputs,
                context,
                bpm,
            );
        }
        self.pending_midi.clear();

        // Process Parameter Modulation Inputs
        if let Some(v) = inputs.get(2).and_then(DataValue::as_control)
            && v.is_finite()
            && v >= 0.0
        {
            let idx = v.fast_round() as usize;
            if idx < self.max_pattern_slot_count() {
                self.current_pattern_index = idx;
            }
        }
        if let Some(v) = inputs.get(3).and_then(DataValue::as_control) {
            self.length_override = if v.is_finite() && v >= 1.0 {
                Some(v.fast_round() as usize)
            } else {
                None
            };
        }
        if let Some(v) = inputs.get(4).and_then(DataValue::as_control)
            && v.is_finite()
            && v >= 0.0
        {
            let idx = v.fast_round() as usize;
            if idx < self.track_count {
                self.active_track_index = idx;
            }
        }
        if let Some(v) = inputs.get(5).and_then(DataValue::as_control) {
            self.recorder.recording_enabled = v > 0.5;
        }
        if let Some(v) = inputs.get(6).and_then(DataValue::as_control) {
            self.recording_mode = v;
        }
        if let Some(v) = inputs.get(7).and_then(DataValue::as_control) {
            self.multi_track_record = v > 0.5;
        }
        if let Some(v) = inputs.get(8).and_then(DataValue::as_control) {
            self.sequence_data.groove_amount = v.clamp(0.0, 1.0);
        }
        if let Some(v) = inputs.get(9).and_then(DataValue::as_control) {
            self.recorder.quantize = v > 0.5;
        }
        if let Some(v) = inputs.get(10).and_then(DataValue::as_control) {
            self.recorder.quantize_grid = match v.fast_round() as usize {
                1 => crate::data_model::QuantizeGrid::Grid1_4,
                2 => crate::data_model::QuantizeGrid::Grid1_8,
                3 => crate::data_model::QuantizeGrid::Grid1_8T,
                4 => crate::data_model::QuantizeGrid::Grid1_16T,
                5 => crate::data_model::QuantizeGrid::Grid1_32,
                6 => crate::data_model::QuantizeGrid::Grid1_64,
                _ => crate::data_model::QuantizeGrid::Grid1_16,
            };
        }
    }

    fn process_incoming_midi(
        &mut self,
        timed_event: &TimedMidiEvent,
        per_track_events: &mut [Vec<TimedMidiEvent>],
        per_track_cv_events: &mut [Vec<TimedCvEvent>],
        inputs: &DataBatch,
        context: &ProcessContext<'_>,
        bpm: f32,
    ) {
        let event_channel = match timed_event.event {
            MidiEvent::NoteOn { channel, .. } | MidiEvent::NoteOff { channel, .. } => channel,
            _ => 0,
        };

        let target_track = if self.multi_track_record {
            event_channel as usize
        } else {
            self.active_track_index
        };

        self.echo_to_monitor_tracks(
            timed_event,
            target_track,
            per_track_events,
            per_track_cv_events,
        );

        let recording_in = inputs.get(1).and_then(DataValue::as_control);
        let is_recording_timeline = recording_in.is_some_and(|v| v > 0.5)
            || (self.recording_mode > 0.5 && self.recorder.recording_enabled);
        let is_recording = is_recording_timeline || self.recorder.recording_enabled;

        if is_recording && context.transport.playing {
            self.record_midi_event(
                timed_event,
                target_track,
                context,
                bpm,
                is_recording_timeline,
            );
        }
    }

    /// Echoes a MIDI event to monitored/armed tracks for real-time listening.
    fn echo_to_monitor_tracks(
        &self,
        timed_event: &TimedMidiEvent,
        target_track: usize,
        per_track_events: &mut [Vec<TimedMidiEvent>],
        per_track_cv_events: &mut [Vec<TimedCvEvent>],
    ) {
        let cv_event = match timed_event.event {
            MidiEvent::NoteOn { note, velocity, .. } => Some(TimedCvEvent {
                timing: timed_event.timing,
                cv1: crate::fast_math::midi_note_to_freq(note),
                cv2: velocity,
            }),
            MidiEvent::NoteOff { note, .. } => Some(TimedCvEvent {
                timing: timed_event.timing,
                cv1: crate::fast_math::midi_note_to_freq(note),
                cv2: 0.0,
            }),
            _ => None,
        };

        let mut monitored_tracks: heapless::Vec<usize, 32> = heapless::Vec::new();
        if self.multi_track_record {
            if target_track < self.track_count && monitored_tracks.push(target_track).is_err() {
                crate::logging::warn!("SequencerNode::echo_to_monitor_tracks: capacity full");
            }
        } else {
            if target_track < self.track_count && monitored_tracks.push(target_track).is_err() {
                crate::logging::warn!("SequencerNode::echo_to_monitor_tracks: capacity full");
            }
            for (track_idx, track) in self.sequence_data.tracks.iter().enumerate() {
                if track.armed
                    && track_idx < self.track_count
                    && track_idx != target_track
                    && monitored_tracks.push(track_idx).is_err()
                {
                    break;
                }
            }
        }

        for track_idx in monitored_tracks {
            per_track_events[track_idx].push(*timed_event);
            if let Some(cv) = cv_event
                && track_idx < per_track_cv_events.len()
            {
                per_track_cv_events[track_idx].push(cv);
            }
        }
    }

    /// Records a MIDI event to the sequencer pattern on armed tracks.
    fn record_midi_event(
        &mut self,
        timed_event: &TimedMidiEvent,
        target_track: usize,
        context: &ProcessContext<'_>,
        bpm: f32,
        is_recording_timeline: bool,
    ) {
        let current_step_f = self
            .clock
            .calculate_step_f(context, bpm, timed_event.timing);

        let mode = if is_recording_timeline {
            crate::modules::sequencer::recorder::RecordingMode::Timeline(context.transport.position)
        } else {
            crate::modules::sequencer::recorder::RecordingMode::Pattern
        };

        let mut any_armed = false;
        if self.multi_track_record {
            if target_track < self.track_count {
                any_armed = true;
                self.recorder.handle_event(
                    timed_event,
                    &mut self.sequence_data,
                    mode,
                    &crate::modules::sequencer::recorder::RecordingContext {
                        current_step_f,
                        active_track_index: target_track,
                        current_pattern_index: self.current_pattern_index,
                        default_steps: self.default_steps,
                    },
                );
            }
        } else {
            let armed_count = self.sequence_data.tracks.len();
            for track_idx in 0..armed_count {
                if self.sequence_data.tracks[track_idx].armed && track_idx < self.track_count {
                    any_armed = true;
                    self.recorder.handle_event(
                        timed_event,
                        &mut self.sequence_data,
                        mode,
                        &crate::modules::sequencer::recorder::RecordingContext {
                            current_step_f,
                            active_track_index: track_idx,
                            current_pattern_index: self.current_pattern_index,
                            default_steps: self.default_steps,
                        },
                    );
                }
            }
        }

        if !any_armed && target_track < self.track_count {
            self.recorder.handle_event(
                timed_event,
                &mut self.sequence_data,
                mode,
                &crate::modules::sequencer::recorder::RecordingContext {
                    current_step_f,
                    active_track_index: target_track,
                    current_pattern_index: self.current_pattern_index,
                    default_steps: self.default_steps,
                },
            );
        }
    }

    pub(crate) fn handle_playback_stop(&mut self, per_track_events: &mut [Vec<TimedMidiEvent>]) {
        self.clock.reset();
        self.current_step = usize::MAX;
        self.per_track_step.fill(0);
        self.per_track_ping_pong_rev.fill(false);
        self.per_track_step_offset.fill(0);
        self.per_track_step_direction.fill(1);
        self.last_pattern_overrides.fill(None);
        self.per_track_last_abs_step.fill(None);
        self.engine.flush_active_notes(per_track_events);
        self.recorder.reset();
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct StepTransitionParams {
    pub(crate) abs_step: i64,
    pub(crate) frame_idx: usize,
    pub(crate) samples_per_step_base_q64: i128,
    pub(crate) is_initial_step: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TrackStepParams {
    pub(crate) track_idx: usize,
    pub(crate) track_pattern_index: usize,
    pub(crate) effective_abs_step: i64,
    pub(crate) frame_idx: usize,
    pub(crate) track_sps_q64: i128,
    pub(crate) clip_just_launched: bool,
    pub(crate) length_override: Option<usize>,
}

impl SequencerNode {
    /// Returns the effective step length of pattern slot `pat_idx` on track 0 for song-chain indexing.
    #[must_use]
    fn song_slot_pattern_len(&self, pat_idx: usize) -> usize {
        let len = self
            .sequence_data
            .tracks
            .first()
            .and_then(|t| t.patterns.get(pat_idx))
            .map_or(0, |p| p.length);
        let eff = if len == 0 { self.default_steps } else { len };
        eff.max(1)
    }

    /// Resolves `(song_position, pattern_index, local_step)` for `abs_step` by summing the
    /// actual per-slot pattern lengths across `self.song_sequence` (modulo total song length).
    #[must_use]
    fn resolve_song_slot(&self, abs_step: i64) -> (usize, usize, i64) {
        let mut total_steps = 0_i64;
        for &pat_idx in &self.song_sequence {
            total_steps = total_steps.saturating_add(self.song_slot_pattern_len(pat_idx) as i64);
        }
        let total = total_steps.max(1);
        let mut rem = abs_step.rem_euclid(total);
        for (song_pos, &pat_idx) in self.song_sequence.iter().enumerate() {
            let slot_len = self.song_slot_pattern_len(pat_idx) as i64;
            if rem < slot_len {
                return (song_pos, pat_idx, rem);
            }
            rem -= slot_len;
        }
        (0, self.song_sequence[0], 0)
    }

    /// Flushes sustaining `active_notes` and pending `deferred_events` immediately for any
    /// track whose clip-launcher override transitioned to `CLIP_STOPPED_CV` (`Some(-1)`).
    pub(crate) fn flush_stopped_clip_tracks(
        &mut self,
        per_track_events: &mut [Vec<TimedMidiEvent>],
    ) {
        if self.last_pattern_overrides.len() < self.track_count {
            self.last_pattern_overrides.resize(self.track_count, None);
        }
        if self.per_track_last_abs_step.len() < self.track_count {
            self.per_track_last_abs_step.resize(self.track_count, None);
        }
        for track_idx in 0..self.track_count {
            let current_override = self
                .pattern_overrides_scratch
                .get(track_idx)
                .copied()
                .flatten();
            if matches!(current_override, Some(idx) if idx < 0) {
                let has_active = self
                    .engine
                    .active_notes
                    .iter()
                    .any(|n| n.port_index == track_idx)
                    || self
                        .engine
                        .deferred_events
                        .iter()
                        .any(|d| d.port_index == track_idx)
                    || self
                        .engine
                        .deferred_cv_events
                        .iter()
                        .any(|d| d.port_index == track_idx);
                if has_active {
                    self.engine
                        .flush_active_notes_for_track(track_idx, 0, per_track_events);
                }
                self.last_pattern_overrides[track_idx] = current_override;
                self.per_track_last_abs_step[track_idx] = None;
            }
        }
    }

    /// Ensures all per-track indexing scratch vectors cover `self.track_count`.
    pub(crate) fn ensure_per_track_step_buffers(&mut self) {
        if self.per_track_step.len() < self.track_count {
            self.per_track_step.resize(self.track_count, 0);
            self.per_track_ping_pong_rev.resize(self.track_count, false);
            self.engine.track_cycle_count.resize(self.track_count, 0);
            self.per_track_step_offset.resize(self.track_count, 0);
            self.per_track_step_direction.resize(self.track_count, 1);
        }
        if self.last_pattern_overrides.len() < self.track_count {
            self.last_pattern_overrides.resize(self.track_count, None);
        }
        if self.per_track_last_abs_step.len() < self.track_count {
            self.per_track_last_abs_step.resize(self.track_count, None);
        }
        if self.per_track_last_time_div_bits.len() < self.track_count {
            self.per_track_last_time_div_bits
                .resize(self.track_count, 1.0_f32.to_bits());
        }
    }

    /// Triggers one track's step transition using an already-resolved effective step index
    /// (`track_abs_step`) and scaled duration (`track_sps_q64`).
    pub(crate) fn trigger_single_track_step(
        &mut self,
        params: TrackStepParams,
        per_track_events: &mut [Vec<TimedMidiEvent>],
        per_track_cv_events: &mut [Vec<TimedCvEvent>],
    ) {
        let TrackStepParams {
            track_idx,
            track_pattern_index,
            effective_abs_step,
            frame_idx,
            track_sps_q64,
            clip_just_launched,
            length_override,
        } = params;
        let (
            pattern_len,
            p_offset,
            p_playback_direction,
            p_swing,
            p_humanize,
            p_transpose,
            p_velocity_multiplier,
        ) = {
            let fill_mode = self.sequence_data.fill_mode;
            let p = self.sequence_data.tracks.get(track_idx).and_then(|t| {
                super::engine::SequencerEngine::resolve_playback_pattern(
                    t,
                    track_pattern_index,
                    fill_mode,
                )
            });
            if let Some(p) = p {
                (
                    p.length,
                    p.offset,
                    p.playback_direction,
                    p.swing,
                    p.humanize,
                    p.transpose,
                    p.velocity_multiplier,
                )
            } else {
                return;
            }
        };
        let pattern_len = length_override.unwrap_or(pattern_len);
        if pattern_len == 0 {
            return;
        }

        let current_cycle = effective_abs_step
            .div_euclid(pattern_len as i64)
            .rem_euclid(i64::from(u32::MAX)) as u32;
        if current_cycle != self.engine.track_cycle_count[track_idx] {
            self.engine.track_cycle_count[track_idx] = current_cycle;
        }

        if clip_just_launched {
            let dir = self.per_track_step_direction[track_idx];
            self.per_track_step_offset[track_idx] = -effective_abs_step * dir;
        }

        let dir_mod = self.per_track_step_direction[track_idx];
        let offset_mod = self.per_track_step_offset[track_idx];
        let base_step = Self::calculate_base_step(
            &mut self.engine.rng,
            &self.per_track_step,
            track_idx,
            effective_abs_step,
            (dir_mod, offset_mod),
            p_playback_direction,
            (pattern_len, p_offset as i32),
        );
        let next_step = ((base_step + p_offset as i64).rem_euclid(pattern_len as i64)) as usize;
        self.per_track_step[track_idx] = next_step;
        if track_idx
            == self
                .active_track_index
                .min(self.track_count.saturating_sub(1))
        {
            self.current_step = next_step;
        }

        let actions = self
            .engine
            .trigger_step_notes_for_track(&mut TriggerContext {
                data: &self.sequence_data,
                track_idx,
                pattern_index: track_pattern_index,
                step: next_step,
                frame_idx,
                samples_per_step: i128_q64_to_f64_soft_free(track_sps_q64),
                swing: p_swing,
                humanize: p_humanize,
                transpose: p_transpose,
                active_harmony: if self.song_mode && self.song_position < self.song_harmony.len() {
                    self.song_harmony[self.song_position]
                } else {
                    None
                },
                velocity_multiplier: p_velocity_multiplier,
                per_track_events,
                per_track_cv_events,
            });

        if actions.reverse_playback {
            let old_dir = self.per_track_step_direction[track_idx];
            self.per_track_step_direction[track_idx] = old_dir.saturating_neg();
            let delta = old_dir.saturating_mul(2).saturating_mul(effective_abs_step);
            self.per_track_step_offset[track_idx] =
                self.per_track_step_offset[track_idx].saturating_add(delta);
        }

        if let Some(jump) = actions.jump_target {
            let jump_i64 = i64::from(jump);
            self.per_track_step_offset[track_idx] =
                self.per_track_step_offset[track_idx].saturating_add(jump_i64);
        }
    }

    pub(crate) fn process_step_transition(
        &mut self,
        params: StepTransitionParams,
        per_track_events: &mut [Vec<TimedMidiEvent>],
        per_track_cv_events: &mut [Vec<TimedCvEvent>],
        length_overrides: &[Option<usize>],
    ) {
        let StepTransitionParams {
            abs_step,
            frame_idx,
            samples_per_step_base_q64,
            is_initial_step,
        } = params;
        let prev_step_delta = if self.transport_speed < 0.0 { 1 } else { -1 };

        let mut song_local_step: Option<i64> = None;
        if self.song_mode && !self.song_sequence.is_empty() {
            let (song_pos, pat_idx, local_step) = self.resolve_song_slot(abs_step);
            self.song_position = song_pos;
            self.current_pattern_index = pat_idx;
            song_local_step = Some(local_step);
        } else if !self.song_mode {
            let active_len_override = length_overrides
                .get(self.active_track_index)
                .copied()
                .flatten();
            let pattern_len =
                self.get_current_pattern_len(self.active_track_index, active_len_override);
            let pattern_len = if pattern_len == 0 {
                self.default_steps
            } else {
                pattern_len
            }
            .max(1);

            let p_time_division = self
                .sequence_data
                .tracks
                .get(self.active_track_index)
                .and_then(|t| t.patterns.get(self.current_pattern_index))
                .map_or(1.0, |p| p.time_division);

            let effective_abs_step = scaled_abs_step(abs_step, p_time_division);
            let prev_effective_abs_step =
                scaled_abs_step(abs_step + prev_step_delta, p_time_division);

            let current_cycle = effective_abs_step.div_euclid(pattern_len as i64);
            let prev_cycle = prev_effective_abs_step.div_euclid(pattern_len as i64);

            if !is_initial_step && current_cycle != prev_cycle {
                let follow_action = self
                    .sequence_data
                    .tracks
                    .get(self.active_track_index)
                    .and_then(|t| t.patterns.get(self.current_pattern_index))
                    .map_or(crate::data_model::sequencer::FollowAction::None, |p| {
                        p.follow_action
                    });

                match follow_action {
                    crate::data_model::sequencer::FollowAction::None => {}
                    crate::data_model::sequencer::FollowAction::Next => {
                        self.current_pattern_index =
                            (self.current_pattern_index + 1) % PATTERNS_PER_TRACK;
                    }
                    crate::data_model::sequencer::FollowAction::Previous => {
                        self.current_pattern_index = (self
                            .current_pattern_index
                            .saturating_add(PATTERNS_PER_TRACK - 1))
                            % PATTERNS_PER_TRACK;
                    }
                    crate::data_model::sequencer::FollowAction::Random => {
                        self.current_pattern_index =
                            (self.engine.rng.next() % PATTERNS_PER_TRACK as u64) as usize;
                    }
                }
            }
        }

        let pattern_len =
            self.get_current_pattern_len(self.active_track_index, self.length_override);
        let eff_pattern_len = if pattern_len == 0 {
            self.default_steps
        } else {
            pattern_len
        };
        let step_for_current = song_local_step.unwrap_or(abs_step);
        self.current_step = if eff_pattern_len > 0 {
            step_for_current.rem_euclid(eff_pattern_len as i64) as usize
        } else {
            0
        };

        self.ensure_per_track_step_buffers();

        for track_idx in 0..self.track_count {
            let current_override = self
                .pattern_overrides_scratch
                .get(track_idx)
                .copied()
                .flatten();
            let prev_override = self.last_pattern_overrides[track_idx];
            let clip_just_launched =
                current_override != prev_override && current_override.is_some_and(|idx| idx >= 0);

            let track_pattern_index = match current_override {
                Some(idx) if idx < 0 => {
                    self.last_pattern_overrides[track_idx] = current_override;
                    self.per_track_last_abs_step[track_idx] = None;
                    continue;
                }
                Some(idx) => idx as usize,
                None => self.current_pattern_index,
            };
            if clip_just_launched {
                self.per_track_last_abs_step[track_idx] = None;
            }

            let raw_div = self
                .sequence_data
                .tracks
                .get(track_idx)
                .and_then(|t| t.patterns.get(track_pattern_index))
                .map_or(1.0, |p| p.time_division);
            let safe_div = sanitize_time_division(raw_div);
            if (safe_div - 1.0).abs() > UNITY_TIME_DIV_EPSILON {
                // Non-unity `time_division` tracks are stepped on their exact scaled clock
                // inside `process_scaled_time_division_tracks` so `div > 1.0` never skips steps.
                continue;
            }
            self.last_pattern_overrides[track_idx] = current_override;

            let is_ping_pong = self
                .sequence_data
                .tracks
                .get(track_idx)
                .and_then(|t| t.patterns.get(track_pattern_index))
                .is_some_and(|p| {
                    matches!(
                        p.playback_direction,
                        crate::data_model::sequencer::PlaybackDirection::PingPong
                    )
                });
            let effective_abs_step = if current_override.is_none() && !is_ping_pong {
                song_local_step.unwrap_or(abs_step)
            } else {
                abs_step
            };
            let length_override = length_overrides.get(track_idx).copied().flatten();
            let div_q64 = i128::from(f32_to_i64_q32_32_soft_free(safe_div).max(1)) << Q32_SHIFT;
            let track_sps_q64 = q64_div_to_q64(samples_per_step_base_q64, div_q64);
            self.trigger_single_track_step(
                TrackStepParams {
                    track_idx,
                    track_pattern_index,
                    effective_abs_step,
                    frame_idx,
                    track_sps_q64,
                    clip_just_launched,
                    length_override,
                },
                per_track_events,
                per_track_cv_events,
            );
        }
    }
}
